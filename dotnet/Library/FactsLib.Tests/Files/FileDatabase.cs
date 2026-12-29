namespace FactsLib.Tests;

public sealed record DrawInputs(Pdf Pdf);

/// <summary>A database with PDFs in an input folder, and a rule that writes an image of each page.</summary>
internal sealed class FileDatabase : IAsyncDisposable
{
    private readonly TempFolder _temp;
    private PartitionKey<Year> _years;
    private InputFolder _scans = null!;
    private OutputFolder _images = null!;

    private FileDatabase(TempFolder temp)
    {
        _temp = temp;
    }

    internal FactsEngine Engine { get; private set; } = null!;
    internal Partition Year { get; private set; } = null!;
    internal Rule<DrawInputs, Page> Draw { get; private set; } = null!;
    internal InputFolder Scans => _scans;
    internal string ScansPath => _temp.PathOf("scans");
    internal string ImagesPath => _temp.PathOf("images");
    internal string DatabasePath => _temp.PathOf("theses.db");
    internal string FilesPath => $"{DatabasePath}.facts";

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    internal static async Task<FileDatabase> Create()
    {
        var database = new FileDatabase(new TempFolder());
        Directory.CreateDirectory(database.ScansPath);
        await database.Open();
        return database;
    }

    internal async Task Open(string? filesFolder = null, OpenHandlers? handlers = null)
    {
        var options = new DatabaseOptions
        {
            Path = DatabasePath,
            FilesFolder = filesFolder,
        };
        await Open(options, handlers ?? TestHandlers.None);
    }

    internal async Task Open(DatabaseOptions options, OpenHandlers handlers)
    {
        var facts = new FactsBuilder();
        _years = facts.PartitionKey<Year>();
        _scans = facts.InputFolder("scans");
        facts.Kind<Pdf>();
        facts.Kind<Page>();
        var images = facts.OutputFolder("images");
        images.Add((Page page) => page.Image);
        _images = images;
        var draw = facts.Rule<DrawInputs>()
            .Producing<Page>()
            .Create("draw", version: 1);
        draw.Anchor(static inputs => inputs.Pdf);
        Draw = draw;
        Engine = await facts.Open(options, handlers, Ct);
        Year = await OpenPartition(ScansPath);
    }

    internal async Task<Partition> OpenPartition(string? scansPath)
    {
        var options = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        if (scansPath is not null)
        {
            options.InputFolders[_scans] = scansPath;
        }
        options.OutputFolders[_images] = ImagesPath;
        return await Engine.OpenPartition(_years, new Year(2026), options, Ct);
    }

    internal Task<PublishResult> Publish(PublishOptions? options = null)
    {
        return Year.Publish(_images, options ?? new PublishOptions(), Ct);
    }

    /// <summary>Publishes, when only one file should be reported.</summary>
    internal async Task<PublishedFile> PublishOne()
    {
        using var result = await Publish();
        return Assert.Single(result.Files);
    }

    internal string PathOf(string name) => _temp.PathOf(name);

    /// <summary>Writes a PDF that was last changed at noon of a day in 2020.</summary>
    internal string WriteScan(string name, string text, int day = 1)
    {
        var path = Path.Combine(path1: ScansPath, path2: name);
        File.WriteAllText(path: path, contents: text);
        var at = new DateTime(year: 2020, month: 1, day: day, hour: 12, minute: 0, second: 0, DateTimeKind.Utc);
        File.SetLastWriteTimeUtc(path, at);
        return path;
    }

    internal async Task<Pdf> RecordScan(string name)
    {
        var pdf = new Pdf(name, await Year.InputFile(_scans, name, Ct));
        using var changes = Year.NewChangeSet();
        changes.Record(pdf);
        await changes.Save(Ct);
        return pdf;
    }

    /// <summary>Runs the rule with code for one job at a time.</summary>
    internal async Task RunDraw(Func<Job<DrawInputs, Page>, Task> code)
    {
        await using var run = await Year.StartRun(Ct);
        var options = new ExecuteAllOptions
        {
            Rules =
            [
                Draw.RunWith(
                    async (chunk, _) =>
                    {
                        foreach (var job in chunk.Jobs)
                        {
                            await code(job);
                        }
                    },
                    chunkSize: 1),
            ],
        };
        await run.ExecuteAll(options, Ct);
        await run.Finish(Ct);
    }

    /// <summary>Runs the rule. Each page has the text of its PDF.</summary>
    internal Task RunDraw()
    {
        return RunDraw(static async job =>
        {
            await using var writer = job.CreateFile("1.png");
            await using (var pdf = job.Inputs.Pdf.File.OpenRead())
            {
                await pdf.CopyToAsync(writer.Stream, Ct);
            }
            var image = await writer.Complete(Ct);
            var page = new Page(PageOf(job), image);
            job.Complete(page);
        });
    }

    internal static PageKey PageOf(Job<DrawInputs, Page> job) => PageOf(job.Inputs.Pdf.Path.GetValue());

    internal static PageKey PageOf(string pdf) => new(pdf, Number: 1);

    internal static async Task<FactFile> Write(FactFileWriter writer, string text)
    {
        await using (writer)
        {
            var bytes = System.Text.Encoding.UTF8.GetBytes(text);
            await writer.Stream.WriteAsync(bytes, Ct);
            return await writer.Complete(Ct);
        }
    }

    internal static async Task<string> Read(FactFile file)
    {
        using var reader = new StreamReader(file.OpenRead());
        return await reader.ReadToEndAsync(Ct);
    }

    internal async Task<Page?> ReadPage(PageKey key)
    {
        await using var pages = Year.QueryAllCurrent<Page>(Ct);
        await foreach (var page in pages)
        {
            var value = page.GetValue();
            if (value.Key == key)
            {
                return value;
            }
        }
        return null;
    }

    /// <summary>The files that jobs and change sets wrote, as paths from the files folder.</summary>
    internal string[] ListWrittenFiles() => ListWrittenFiles(FilesPath);

    internal static string[] ListWrittenFiles(string folder)
    {
        string[] owners = ["attempts", "manual"];
        return
        [
            .. owners
                .SelectMany(owner => ListFiles(folder: folder, subfolder: owner))
                .Order(StringComparer.Ordinal),
        ];
    }

    private static IEnumerable<string> ListFiles(string folder, string subfolder)
    {
        var path = Path.Combine(path1: folder, path2: subfolder);
        return ListFiles(path)
            .Select(file => $"{subfolder}/{file}");
    }

    /// <summary>The files of a folder and its subfolders, as paths from it, in the order of their names.</summary>
    internal static string[] ListFiles(string folder)
    {
        if (!Directory.Exists(folder))
        {
            return [];
        }
        return
        [
            .. Directory.EnumerateFiles(path: folder, searchPattern: "*", SearchOption.AllDirectories)
                .Select(path => Path.GetRelativePath(relativeTo: folder, path: path))
                .Select(static path => path.Replace(oldChar: '\\', newChar: '/'))
                .Order(StringComparer.Ordinal),
        ];
    }

    internal async Task<List<FileProblem>> FindProblems(FileHashing hashing = FileHashing.IfSizeOrTimeChanged)
    {
        var options = new ChangedFilesOptions
        {
            Hashing = hashing,
        };
        await using var problems = Year.QueryChangedFiles(options, Ct);
        return await problems.ToListAsync(Ct);
    }

    public async ValueTask DisposeAsync()
    {
        await Engine.DisposeAsync();
        _temp.Dispose();
    }
}
