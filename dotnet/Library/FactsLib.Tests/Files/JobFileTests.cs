namespace FactsLib.Tests;

/// <summary>Files that jobs write, as in chapter 9 of the guide.</summary>
public sealed class JobFileTests
{
    private static readonly PageKey First = new("ion.pdf", Number: 1);

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    private static async Task<FileDatabase> CreateDatabase()
    {
        var database = await FileDatabase.Create();
        database.WriteScan(name: "ion.pdf", text: "ion");
        await database.RecordScan("ion.pdf");
        return database;
    }

    [Fact]
    public async Task AJobCanWriteFiles()
    {
        await using var database = await CreateDatabase();
        await database.RunDraw();

        var page = await database.ReadPage(First);

        Assert.NotNull(page);
        Assert.Equal(expected: "1.png", actual: page.Image.Path);
        Assert.Equal(expected: "ion", actual: await FileDatabase.Read(page.Image));
        var file = Assert.Single(database.ListWrittenFiles());
        Assert.Matches("^attempts/[0-9]+/0_1.png$", file);
    }

    [Fact]
    public async Task AJobCanCopyAFile()
    {
        await using var database = await CreateDatabase();
        await database.RunDraw(static async job =>
        {
            var copy = await job.CopyFile(job.Inputs.Pdf.File.GetValue(), "1.png", Ct);
            var page = new Page(FileDatabase.PageOf(job), copy);
            job.Complete(page);
        });

        var page = await database.ReadPage(First);

        Assert.NotNull(page);
        Assert.Equal(expected: "ion", actual: await FileDatabase.Read(page.Image));
    }

    [Fact]
    public async Task AJobWritesFilesWhileTheDatabaseIsLocked()
    {
        await using var database = await CreateDatabase();
        await database.RunDraw(async job =>
        {
            FactFile image;
            using (new WriteLock(database.DatabasePath))
            {
                image = await FileDatabase.Write(job.CreateFile("1.png"), "ion");
            }
            var page = new Page(FileDatabase.PageOf(job), image);
            job.Complete(page);
        });

        Assert.NotNull(await database.ReadPage(First));
    }

    [Fact]
    public async Task AJobCannotUseANameTwice()
    {
        await using var database = await CreateDatabase();
        await database.RunDraw(static async job =>
        {
            var image = await FileDatabase.Write(job.CreateFile("a.png"), "a");
            Assert.ThrowsAny<Exception>(() => job.CreateFile("A.png"));
            await Assert.ThrowsAnyAsync<Exception>(() => job.CopyFile(image, "a.png", Ct));
            var page = new Page(FileDatabase.PageOf(job), image);
            job.Complete(page);
        });

        Assert.NotNull(await database.ReadPage(First));
    }

    [Fact]
    public async Task AJobCannotOutputAFileOfSomethingElse()
    {
        await using var database = await CreateDatabase();
        await database.RunDraw(static job =>
        {
            var page = new Page(FileDatabase.PageOf(job), job.Inputs.Pdf.File.GetValue());
            Assert.Throws<ArgumentException>(() => job.Complete(page));
            job.Fail("The file is an input.");
            return Task.CompletedTask;
        });

        Assert.Null(await database.ReadPage(First));
    }

    [Fact]
    public async Task OnlyFilesOfCurrentFactsAreKept()
    {
        await using var database = await CreateDatabase();
        await database.RunDraw();
        var before = Assert.Single(database.ListWrittenFiles());
        database.WriteScan(name: "ion.pdf", text: "ion 2", day: 2);
        await database.RecordScan("ion.pdf");
        await database.RunDraw(static async job =>
        {
            await FileDatabase.Write(job.CreateFile("unused.png"), "unused");
            var image = await FileDatabase.Write(job.CreateFile("1.png"), "ion 2");
            var page = new Page(FileDatabase.PageOf(job), image);
            job.Complete(page);
        });

        await database.Engine.DeleteUnusedFiles(Ct);

        var file = Assert.Single(database.ListWrittenFiles());
        Assert.NotEqual(expected: before, actual: file);
        var page = await database.ReadPage(First);
        Assert.NotNull(page);
        Assert.Equal(expected: "ion 2", actual: await FileDatabase.Read(page.Image));
    }

    [Fact]
    public async Task FilesOfAFailedJobAreDeletedLater()
    {
        await using var database = await CreateDatabase();
        await database.RunDraw(static async job =>
        {
            await FileDatabase.Write(job.CreateFile("1.png"), "ion");
            job.Fail("The page is empty.");
        });
        Assert.Single(database.ListWrittenFiles());

        await database.Engine.DeleteUnusedFiles(Ct);

        Assert.Empty(database.ListWrittenFiles());
    }

    [Fact]
    public async Task UnusedFilesCannotBeDeletedDuringARun()
    {
        await using var database = await CreateDatabase();
        await using (await database.Year.StartRun(Ct))
        {
            await Assert.ThrowsAsync<RunAlreadyOpenException>(() => database.Engine.DeleteUnusedFiles(Ct));
        }

        await database.Engine.DeleteUnusedFiles(Ct);
    }

    [Fact]
    public async Task FilesOfAnOpenChangeSetAreKept()
    {
        await using var database = await CreateDatabase();
        using var changes = database.Year.NewChangeSet();
        var files = await changes.GetFileSet(Ct);
        var image = await FileDatabase.Write(files.CreateFile("1.png"), "typed");

        await database.Engine.DeleteUnusedFiles(Ct);

        changes.AddManualEntry(new Page(First, image));
        await changes.Save(Ct);
        Assert.Equal(expected: "typed", actual: await FileDatabase.Read(image));
    }
}
