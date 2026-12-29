namespace FactsLib.Tests;

/// <summary>Publishing files to an output folder, as in chapter 10 of the guide.</summary>
public sealed class PublishingTests
{
    private static readonly PublishOptions Overwrite = new()
    {
        EditedFiles = EditedFiles.Overwrite,
    };

    private static readonly PublishOptions DryRun = new()
    {
        DryRun = true,
    };

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    private static async Task<DocumentsDatabase> CreateDatabase()
    {
        var database = await DocumentsDatabase.Create();
        await database.EnterPackage(student: "Ion", name: "ion.zip", text: "ion 1");
        return database;
    }

    [Fact]
    public async Task FilesOfSeveralKindsAreInOneFolder()
    {
        await using var database = await CreateDatabase();
        await database.EnterReview(student: "Ion", name: "reviews/ion.pdf", text: "good");

        using var result = await database.Publish();

        string[] expected =
        [
            "Added: ion.zip",
            "Added: reviews/ion.pdf",
        ];
        var actual = result.Files.Select(static file => file.ToString());
        Assert.Equal(expected: expected, actual: actual);
        Assert.Equal(expected: "ion 1", actual: database.ReadPublished("ion.zip"));
        Assert.Equal(expected: "good", actual: database.ReadPublished("reviews/ion.pdf"));
        var package = Assert.Single(result.Files[0].Facts)
            .As<StudentPackage>();
        Assert.Equal(expected: "Ion", actual: package.Student.GetValue());
        var review = Assert.Single(result.Files[1].Facts);
        var isPackage = review.TryAs<StudentPackage>(out _);
        Assert.False(isPackage);
        var isReview = review.TryAs<StudentReview>(out _);
        Assert.True(isReview);
    }

    [Fact]
    public async Task AFactWithoutAFilePublishesNothing()
    {
        await using var database = await DocumentsDatabase.Create();
        using var changes = database.Year.NewChangeSet();
        changes.AddManualEntry(new StudentReview("Ion", Pdf: null));
        await changes.Save(Ct);

        Assert.Empty(await database.PublishAll());
    }

    [Fact]
    public async Task ANewVersionReplacesTheFile()
    {
        await using var database = await CreateDatabase();
        await database.PublishAll();

        Assert.Equal(expected: ["Unchanged: ion.zip"], actual: await database.PublishAll());
        await database.EnterPackage(student: "Ion", name: "ion.zip", text: "ion 2");
        Assert.Equal(expected: ["Replaced: ion.zip"], actual: await database.PublishAll());

        Assert.Equal(expected: "ion 2", actual: database.ReadPublished("ion.zip"));
    }

    [Fact]
    public async Task AFileWithoutACurrentFactIsDeleted()
    {
        await using var database = await CreateDatabase();
        await database.EnterPackage(student: "Ana", name: "old/ana.zip", text: "ana");
        await database.PublishAll();
        await database.WithdrawPackage("Ana");

        var actual = await database.PublishAll();

        string[] expected =
        [
            "Unchanged: ion.zip",
            "Deleted: old/ana.zip",
        ];
        Assert.Equal(expected: expected, actual: actual);
        Assert.Equal(expected: ["ion.zip"], actual: database.ListPublished());
        var folder = database.PublishedPath("old");
        Assert.False(Directory.Exists(folder));
    }

    [Fact]
    public async Task AnEditedFileStaysUnlessTheHostOverwritesIt()
    {
        await using var database = await CreateDatabase();
        await database.PublishAll();
        database.Edit(name: "ion.zip", text: "edited");

        var kept = await database.PublishOne();
        Assert.Equal(expected: PublishStatus.Edited, actual: kept.Status);
        Assert.Single(kept.Facts);
        Assert.Equal(expected: "edited", actual: database.ReadPublished("ion.zip"));

        Assert.Equal(expected: ["Overwritten: ion.zip"], actual: await database.PublishAll(Overwrite));
        Assert.Equal(expected: "ion 1", actual: database.ReadPublished("ion.zip"));
    }

    [Fact]
    public async Task AnEditedFileWithoutAFactAlwaysStays()
    {
        await using var database = await CreateDatabase();
        await database.PublishAll();
        database.Edit(name: "ion.zip", text: "edited");
        await database.WithdrawPackage("Ion");

        var file = await database.PublishOne(Overwrite);

        Assert.Equal(expected: PublishStatus.Edited, actual: file.Status);
        Assert.Empty(file.Facts);
        Assert.Equal(expected: "edited", actual: database.ReadPublished("ion.zip"));
    }

    [Fact]
    public async Task AFileOfTheUserIsNotReported()
    {
        await using var database = await CreateDatabase();
        await database.PublishAll();
        database.Edit(name: "notes.txt", text: "mine");

        Assert.Equal(expected: ["Unchanged: ion.zip"], actual: await database.PublishAll(Overwrite));
        Assert.Equal(expected: ["ion.zip", "notes.txt"], actual: database.ListPublished());
    }

    [Fact]
    public async Task NoneOfTheFilesWithOneNameIsPublished()
    {
        await using var database = await CreateDatabase();
        await database.PublishAll();
        await database.EnterReview(student: "Ana", name: "ION.zip", text: "ana");

        using var result = await database.Publish(Overwrite);

        var file = Assert.Single(result.Files);
        Assert.Equal(expected: PublishStatus.NameCollision, actual: file.Status);
        Assert.False(file.Error.HasValue);
        var kinds = file.Facts
            .Select(static fact => fact.Kind.Name)
            .Order(StringComparer.Ordinal);
        Assert.Equal(expected: [nameof(StudentPackage), nameof(StudentReview)], actual: kinds);
        Assert.Empty(database.ListPublished());
    }

    [Fact]
    public async Task ADryRunOnlyTellsWhatWouldHappen()
    {
        await using var database = await CreateDatabase();

        Assert.Equal(expected: ["Added: ion.zip"], actual: await database.PublishAll(DryRun));

        Assert.False(Directory.Exists(database.OutputPath));
    }

    [Fact]
    public async Task OnlyHashingFindsAnEditThatKeepsTheSizeAndTime()
    {
        await using var database = await CreateDatabase();
        await database.PublishAll();
        var path = database.PublishedPath("ion.zip");
        var at = File.GetLastWriteTimeUtc(path);
        database.Edit(name: "ion.zip", text: "ION 1");
        File.SetLastWriteTimeUtc(path, at);
        var always = new PublishOptions
        {
            Hashing = FileHashing.Always,
        };

        Assert.Equal(expected: ["Unchanged: ion.zip"], actual: await database.PublishAll());
        Assert.Equal(expected: ["Edited: ion.zip"], actual: await database.PublishAll(always));
    }

    [Fact]
    public async Task OneFileCanFail()
    {
        await using var database = await CreateDatabase();
        await database.EnterPackage(student: "Ana", name: "ana.zip", text: "ana");
        Directory.CreateDirectory(database.PublishedPath("ana.zip"));

        using var result = await database.Publish(Overwrite);

        Assert.Equal(expected: "Failed: ana.zip", actual: result.Files[0].ToString());
        var hasError = result.Files[0].Error.TryGetValue(out var error);
        Assert.True(hasError);
        Assert.NotEmpty(error.Message);
        Assert.Single(result.Files[0].Facts);
        Assert.Equal(expected: "Added: ion.zip", actual: result.Files[1].ToString());
        Assert.False(result.Files[1].Error.HasValue);
    }

    [Fact]
    public async Task TheFactsCannotBeReadAfterDisposing()
    {
        await using var database = await CreateDatabase();
        var result = await database.Publish();
        var file = Assert.Single(result.Files);
        var package = Assert.Single(file.Facts)
            .As<StudentPackage>();

        result.Dispose();

        Assert.Throws<ObjectDisposedException>(() => package.Student.GetValue());
        Assert.Throws<ObjectDisposedException>(() => file.Facts[0].As<StudentPackage>());
        Assert.Equal(expected: "ion.zip", actual: file.Path);
    }

    [Fact]
    public async Task TheFactsCannotBeReadAfterTheEngineWasDisposed()
    {
        await using var database = await CreateDatabase();
        using var result = await database.Publish();

        await database.Engine.DisposeAsync();

        Assert.Throws<ObjectDisposedException>(() => result.Files[0].Facts[0].As<StudentPackage>());
    }

    [Fact]
    public async Task ACancelledPublishThrows()
    {
        await using var database = await CreateDatabase();
        using var source = new CancellationTokenSource();
        await source.CancelAsync();

        await Assert.ThrowsAnyAsync<OperationCanceledException>(
            () => database.Year.Publish(database.Rules.Documents, new PublishOptions(), source.Token));
    }

    [Fact]
    public async Task NothingChangesWithoutTheFilesOfTheEngine()
    {
        await using var database = await CreateDatabase();
        await database.PublishAll();
        await database.EnterPackage(student: "Ion", name: "ion.zip", text: "ion 2");
        Directory.Move(sourceDirName: database.FilesPath, destDirName: database.PathOf("elsewhere"));

        await Assert.ThrowsAsync<InvalidOperationException>(() => database.Publish());

        Assert.Equal(expected: "ion 1", actual: database.ReadPublished("ion.zip"));
    }

    [Fact]
    public async Task ThePartitionNeedsAPath()
    {
        await using var database = await DocumentsDatabase.Create();
        await using var other = await database.OpenYear(2025, outputPath: null);

        await Assert.ThrowsAsync<ArgumentException>(
            () => other.Publish(database.Rules.Documents, new PublishOptions(), Ct));
    }

    [Fact]
    public async Task AFolderOfAnotherEngineIsRefused()
    {
        await using var database = await DocumentsDatabase.Create();
        var foreign = new DocumentRules(new FactsBuilder());

        await Assert.ThrowsAsync<ArgumentException>(
            () => database.Year.Publish(foreign.Documents, new PublishOptions(), Ct));
    }

    [Theory]
    [InlineData("documents/2025")]
    [InlineData("theses.db.facts")]
    public async Task OverlappingFoldersAreRefused(string name)
    {
        await using var database = await DocumentsDatabase.Create();
        var path = database.PathOf(name);

        await Assert.ThrowsAsync<ArgumentException>(() => database.OpenYear(2025, path));
    }

    [Fact]
    public async Task AFileOfAnotherPartitionIsNotReplaced()
    {
        await using var database = await CreateDatabase();
        await database.PublishAll();
        await database.Year.DisposeAsync();
        await using var other = await database.OpenYear(2025, database.OutputPath);
        await DocumentsDatabase.Enter(other, name: "ion.zip", text: "2025", static file => new StudentPackage("Ion", file));

        using var result = await other.Publish(database.Rules.Documents, Overwrite, Ct);

        var file = Assert.Single(result.Files);
        Assert.Equal(expected: PublishStatus.NameCollision, actual: file.Status);
        Assert.Equal(expected: "ion 1", actual: database.ReadPublished("ion.zip"));
    }

    [Fact]
    public async Task FactsAreFoundByAPublishedFile()
    {
        await using var database = await CreateDatabase();
        await database.PublishAll();
        database.Edit(name: "ion.zip", text: "edited");

        var path = database.PublishedPath("ion.zip");
        await using var found = database.Year.QueryFactsByFile(path, Ct);
        var fact = Assert.Single(await found.ToListAsync(Ct));

        var package = Assert.IsType<StudentPackage>(fact);
        Assert.Equal(expected: "Ion", actual: package.Student);
    }

    [Fact]
    public async Task FreshnessTellsWhetherTheJobMayRun()
    {
        await using var database = await FileDatabase.Create();
        database.WriteScan(name: "ion.pdf", text: "ion");
        await database.RecordScan("ion.pdf");
        await database.RunDraw();

        var before = await database.PublishOne();
        Assert.True(before.Freshness.IsUpToDate);
        database.WriteScan(name: "ion.pdf", text: "ion 2", day: 2);
        await database.RecordScan("ion.pdf");
        var file = await database.PublishOne();

        Assert.Equal(expected: PublishStatus.Unchanged, actual: file.Status);
        Assert.True(file.Freshness.JobMayRun);
        Assert.False(file.Freshness.IsOutdatedManualEntry);
        Assert.False(file.Freshness.IsUpToDate);
    }

    [Fact]
    public async Task FreshnessTellsAboutOutdatedManualEntries()
    {
        await using var database = await FileDatabase.Create();
        database.WriteScan(name: "ion.pdf", text: "ion");
        await database.RecordScan("ion.pdf");
        await database.RunDraw();
        using (var changes = database.Year.NewChangeSet())
        {
            var files = await changes.GetFileSet(Ct);
            var image = await FileDatabase.Write(files.CreateFile("1.png"), "better");
            var key = FileDatabase.PageOf("ion.pdf");
            changes.AddManualEntry(new Page(key, image));
            await changes.Save(Ct);
        }
        var before = await database.PublishOne();
        Assert.True(before.Freshness.IsUpToDate);

        database.WriteScan(name: "ion.pdf", text: "ion 2", day: 2);
        await database.RecordScan("ion.pdf");
        await database.RunDraw();
        var file = await database.PublishOne();

        Assert.True(file.Freshness.IsOutdatedManualEntry);
        Assert.False(file.Freshness.JobMayRun);
    }
}
