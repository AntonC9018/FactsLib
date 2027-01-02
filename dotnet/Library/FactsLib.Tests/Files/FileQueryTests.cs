namespace FactsLib.Tests;

/// <summary>Checking files and finding the facts that have one, as in chapter 9 of the guide.</summary>
public sealed class FileQueryTests
{
    private static readonly PageKey First = new("ion.pdf", Number: 1);

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    /// <summary>Has two PDFs, and a page of each.</summary>
    private static async Task<FileDatabase> CreateDatabase()
    {
        var database = await FileDatabase.Create();
        foreach (var name in new[] { "ion", "ana" })
        {
            database.WriteScan($"{name}.pdf", name);
            await database.RecordScan($"{name}.pdf");
        }
        await database.RunDraw();
        return database;
    }

    [Fact]
    public async Task FilesThatAreFineAreNotReported()
    {
        await using var database = await CreateDatabase();

        Assert.Empty(await database.FindProblems());
        Assert.Empty(await database.FindProblems(FileHashing.Always));
    }

    [Fact]
    public async Task AnInputFileIsReportedWithoutAJob()
    {
        await using var database = await CreateDatabase();
        var path = database.WriteScan(name: "ion.pdf", text: "ion 2", day: 2);

        var problem = Assert.Single(await database.FindProblems());

        Assert.Equal(expected: FileProblemKind.Changed, actual: problem.Problem);
        Assert.Equal(expected: path, actual: problem.FullPath);
        Assert.Equal(expected: "ion.pdf", actual: problem.File.Path);
        Assert.Same(expected: database.Scans, actual: problem.File.Folder);
        Assert.Null(problem.Job);
    }

    [Fact]
    public async Task AMissingFileOfAJobIsReportedWithIt()
    {
        await using var database = await CreateDatabase();
        var page = await database.ReadPage(First);
        Assert.NotNull(page);
        File.Delete(page.Image.FullPath);

        var problem = Assert.Single(await database.FindProblems());

        Assert.Equal(expected: FileProblemKind.Missing, actual: problem.Problem);
        Assert.Equal(expected: page.Image, actual: problem.File);
        Assert.NotNull(problem.Job);
        Assert.Same(expected: database.Draw, actual: problem.Job.Value.Rule);
    }

    [Fact]
    public async Task OnlyHashingFindsAChangeThatKeepsTheTime()
    {
        await using var database = await CreateDatabase();
        database.WriteScan(name: "ion.pdf", text: "ION");

        Assert.Empty(await database.FindProblems());
        var problem = Assert.Single(await database.FindProblems(FileHashing.Always));
        Assert.Equal(expected: FileProblemKind.Changed, actual: problem.Problem);
    }

    private sealed class Reports : List<FileCheckProgress>, IProgress<FileCheckProgress>
    {
        public void Report(FileCheckProgress value) => Add(value);
    }

    [Fact]
    public async Task ACheckTellsHowFarItIs()
    {
        await using var database = await CreateDatabase();
        // The pages and the PDFs have two files each.
        database.WriteScan(name: "ion.pdf", text: "ion 2", day: 2);
        var reports = new Reports();
        var options = new ChangedFilesOptions
        {
            Progress = reports,
        };

        await using var problems = database.Year.QueryChangedFiles(options, Ct);
        Assert.Empty(reports);
        Assert.Single(await problems.ToListAsync(Ct));

        Assert.All(reports, static report => Assert.Equal(expected: 4, actual: report.TotalCount));
        var counts = reports
            .Select(static report => report.CheckedCount)
            .ToList();
        Assert.Equal(expected: 4, actual: counts[^1]);
        Assert.Equal(expected: counts.Order(), actual: counts);

        // The files are not checked again.
        Assert.Single(await problems.ToListAsync(Ct));
        Assert.Equal(expected: counts.Count, actual: reports.Count);
    }

    [Fact]
    public async Task AHandlerThatThrowsEndsTheCheck()
    {
        await using var database = await CreateDatabase();
        var options = new ChangedFilesOptions
        {
            Progress = new ClosedWindow(),
        };

        await using var problems = database.Year.QueryChangedFiles(options, Ct);

        await Assert.ThrowsAsync<TimeoutException>(async () => await problems.ToListAsync(Ct));
    }

    private sealed class ClosedWindow : IProgress<FileCheckProgress>
    {
        public void Report(FileCheckProgress value) => throw new TimeoutException("The window was closed.");
    }

    [Fact]
    public async Task ANewTimeIsSavedIfTheContentIsTheSame()
    {
        await using var database = await CreateDatabase();
        database.WriteScan(name: "ion.pdf", text: "ion", day: 2);

        Assert.Empty(await database.FindProblems());

        await using var pdfs = database.Year.QueryAllCurrent<Pdf>(Ct);
        var days = await pdfs
            .Select(static pdf => pdf.GetValue())
            .Where(static pdf => pdf.Path == "ion.pdf")
            .Select(static pdf => pdf.File.ModifiedAt.Day)
            .ToListAsync(Ct);
        Assert.Equal(expected: [2], actual: days);
    }

    [Fact]
    public async Task FactsAreFoundByTheirFile()
    {
        await using var database = await CreateDatabase();
        var page = await database.ReadPage(First);
        Assert.NotNull(page);

        async Task<List<object>> Find(string path)
        {
            await using var facts = database.Year.QueryFactsByFile(path, Ct);
            return await facts.ToListAsync(Ct);
        }

        var pages = await Find(page.Image.FullPath);
        Assert.Equal(expected: page, actual: Assert.Single(pages));
        var pdfs = await Find(Path.Combine(database.ScansPath, "ion.pdf"));
        var pdf = Assert.IsType<Pdf>(Assert.Single(pdfs));
        Assert.Equal(expected: "ion.pdf", actual: pdf.Path);
        Assert.Empty(await Find(database.DatabasePath));
    }

    [Fact]
    public async Task AFactWithoutAClassIsFoundAsAnAccessor()
    {
        using var temp = new TempFolder();
        var facts = new FactsBuilder();
        var years = facts.PartitionKey<Year>();
        var scans = facts.InputFolder("scans");
        var kind = facts.AddKind("scan");
        var number = kind.AddProperty<int>("number", PropertyFlags.Key);
        var file = kind.AddProperty<FactFile>("file");
        FactKind scan = kind;
        var databasePath = temp.PathOf("facts.db");
        await using var engine = await facts.Open($"Data Source={databasePath}", TestHandlers.None, Ct);
        var options = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        options.InputFolders[scans] = temp.Root;
        await using var year = await engine.OpenPartition(years, new Year(2026), options, Ct);
        var path = temp.WriteFile(directory: temp.Root, name: "1.pdf", "ion"u8);
        using var changes = year.NewChangeSet();
        var input = await year.InputFile(scans, "1.pdf", Ct);
        var fact = scan
            .NewFact()
            .Set(number, 1)
            .Set(file, input);
        changes.Record(fact);
        await changes.Save(Ct);

        await using var found = year.QueryFactsByFile(path, Ct);
        await foreach (var item in found)
        {
            var accessor = Assert.IsType<Accessor>(item);
            Assert.Equal(expected: 1, actual: accessor.GetValue(number));
            return;
        }
        Assert.Fail("The fact was not found.");
    }

    [Fact]
    public async Task AHashIsReusedUnlessTheHostSaysOtherwise()
    {
        await using var database = await CreateDatabase();
        var before = await database.Year.InputFile(database.Scans, "ion.pdf", Ct);
        // The size and time are the same.
        database.WriteScan(name: "ion.pdf", text: "ION");

        var reused = await database.Year.InputFile(database.Scans, "ion.pdf", Ct);
        var options = new InputFileOptions
        {
            Hashing = FileHashing.Always,
        };
        var hashed = await database.Year.InputFile(database.Scans, "ion.pdf", options, Ct);

        Assert.Equal(expected: before, actual: reused);
        Assert.NotEqual(expected: before.Hash, actual: hashed.Hash);
    }

    [Fact]
    public async Task AFileThatJustChangedIsHashedAgain()
    {
        await using var database = await FileDatabase.Create();
        var path = database.WriteScan(name: "ion.pdf", text: "ion");
        var now = DateTime.UtcNow;
        File.SetLastWriteTimeUtc(path, now);
        var before = await database.RecordScan("ion.pdf");
        await File.WriteAllTextAsync(path: path, contents: "ana", Ct);
        File.SetLastWriteTimeUtc(path, now);

        var after = await database.Year.InputFile(database.Scans, "ion.pdf", Ct);

        Assert.Equal(expected: before.File.ModifiedAt, actual: after.ModifiedAt);
        Assert.NotEqual(expected: before.File.Hash, actual: after.Hash);
    }
}
