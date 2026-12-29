namespace FactsLib.Tests;

[FactKind]
public sealed record StudentPackage([FactKey] string Student, FactFile Zip);

[FactKind]
public sealed record StudentReview([FactKey] string Student, FactFile? Pdf);

public sealed record DocumentInputs(Pdf Pdf);

/// <summary>The declarations of chapter 10 of the guide. The tests enter what the rules would output.</summary>
internal sealed class DocumentRules
{
    internal DocumentRules(FactsBuilder facts)
    {
        Years = facts.PartitionKey<Year>();
        facts.Kind<Pdf>();
        Packages = facts.Kind<StudentPackage>();
        Reviews = facts.Kind<StudentReview>();
        Documents = facts.OutputFolder("documents", folder =>
        {
            folder.Add(Packages, p => p.Zip);
            folder.Add(Reviews, r => r.Pdf);
        });
        var pack = facts.Rule<DocumentInputs>()
            .Producing<StudentPackage>()
            .Create("pack", version: 1);
        pack.Anchor(static inputs => inputs.Pdf);
        var review = facts.Rule<DocumentInputs>()
            .Producing<StudentReview>()
            .Create("review", version: 1);
        review.Anchor(static inputs => inputs.Pdf);
    }

    internal PartitionKey<Year> Years { get; }
    internal FactKind<StudentPackage> Packages { get; }
    internal FactKind<StudentReview> Reviews { get; }
    internal OutputFolder Documents { get; }
}

/// <summary>A database whose files are all of manual entries, and a folder they are published to.</summary>
internal sealed class DocumentsDatabase : IAsyncDisposable
{
    private readonly TempFolder _temp = new();

    private DocumentsDatabase()
    {
    }

    internal DocumentRules Rules { get; private set; } = null!;
    internal FactsEngine Engine { get; private set; } = null!;
    internal Partition Year { get; private set; } = null!;
    internal string OutputPath => _temp.PathOf("documents");
    internal string FilesPath => _temp.PathOf("theses.db.facts");

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    internal static async Task<DocumentsDatabase> Create()
    {
        var database = new DocumentsDatabase();
        var facts = new FactsBuilder();
        database.Rules = new DocumentRules(facts);
        var path = database._temp.PathOf("theses.db");
        database.Engine = await facts.Open($"Data Source={path}", TestHandlers.None, Ct);
        database.Year = await database.OpenYear(2026, database.OutputPath);
        return database;
    }

    internal async Task<Partition> OpenYear(int year, string? outputPath)
    {
        var options = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        if (outputPath is not null)
        {
            options.OutputFolders[Rules.Documents] = outputPath;
        }
        return await Engine.OpenPartition(Rules.Years, new Year(year), options, Ct);
    }

    internal string PathOf(string name) => _temp.PathOf(name);

    internal Task EnterPackage(string student, string name, string text)
    {
        return Enter(Year, name: name, text: text, file => new StudentPackage(student, file));
    }

    internal Task EnterReview(string student, string name, string text)
    {
        return Enter(Year, name: name, text: text, file => new StudentReview(student, file));
    }

    internal static async Task Enter<TFact>(Partition year, string name, string text, Func<FactFile, TFact> create)
        where TFact : notnull
    {
        using var changes = year.NewChangeSet();
        var files = await changes.GetFileSet(Ct);
        var file = await FileDatabase.Write(files.CreateFile(name), text);
        changes.AddManualEntry(create(file));
        await changes.Save(Ct);
    }

    internal async Task WithdrawPackage(string student)
    {
        using var changes = Year.NewChangeSet();
        changes.WithdrawManualEntry(StudentPackage.NewKey(student));
        await changes.Save(Ct);
    }

    internal Task<PublishResult> Publish(PublishOptions? options = null)
    {
        return Year.Publish(Rules.Documents, options ?? new PublishOptions(), Ct);
    }

    /// <summary>Publishes, and returns the status and path of each file.</summary>
    internal async Task<string[]> PublishAll(PublishOptions? options = null)
    {
        using var result = await Publish(options);
        return [.. result.Files.Select(static file => file.ToString())];
    }

    /// <summary>Publishes, when only one file should be reported.</summary>
    internal async Task<PublishedFile> PublishOne(PublishOptions? options = null)
    {
        using var result = await Publish(options);
        return Assert.Single(result.Files);
    }

    internal string PublishedPath(string name) => Path.Combine(path1: OutputPath, path2: name);

    internal string ReadPublished(string name) => File.ReadAllText(PublishedPath(name));

    /// <summary>Changes a published file, as the user could.</summary>
    internal void Edit(string name, string text) => File.WriteAllText(path: PublishedPath(name), contents: text);

    internal string[] ListPublished() => FileDatabase.ListFiles(OutputPath);

    public async ValueTask DisposeAsync()
    {
        await Engine.DisposeAsync();
        _temp.Dispose();
    }
}
