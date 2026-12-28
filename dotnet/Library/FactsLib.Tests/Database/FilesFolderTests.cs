namespace FactsLib.Tests;

/// <summary>Which folder has the files of a database, as in chapter 9 of the guide.</summary>
public sealed class FilesFolderTests
{
    private static readonly PageKey First = new("ion.pdf", Number: 1);

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    /// <summary>A closed database that has the file of one manual entry.</summary>
    private static async Task<FileDatabase> CreateClosed()
    {
        var database = await FileDatabase.Create();
        using (var changes = database.Year.NewChangeSet())
        {
            var files = await changes.GetFileSet(Ct);
            var image = await FileDatabase.Write(files.CreateFile("1.png"), "typed");
            changes.AddManualEntry(new Page(First, image));
            await changes.Save(Ct);
        }
        await database.Engine.DisposeAsync();
        return database;
    }

    private static OpenHandlers WhenMissing(Func<FilesFolderNeed, CancellationToken, Task> handler)
    {
        return new OpenHandlers
        {
            OnMigrationNeeded = TestHandlers.None.OnMigrationNeeded,
            OnFilesFolderMissing = handler,
        };
    }

    private static async Task<string> ReadFirst(FileDatabase database)
    {
        var page = await database.ReadPage(First);
        Assert.NotNull(page);
        return await FileDatabase.Read(page.Image);
    }

    [Fact]
    public async Task TheFolderIsCreatedWithTheFirstFile()
    {
        await using var database = await FileDatabase.Create();
        await database.Engine.DisposeAsync();
        // Nothing is missing, since no file was written.
        await database.Open();
        Assert.False(Directory.Exists(database.FilesPath));

        using var changes = database.Year.NewChangeSet();
        var files = await changes.GetFileSet(Ct);
        await using var writer = files.CreateFile("1.png");

        Assert.True(Directory.Exists(database.FilesPath));
    }

    [Fact]
    public async Task TheHostCanSayWhereTheFilesAreNow()
    {
        await using var database = await CreateClosed();
        var moved = database.PathOf("moved");
        Directory.Move(database.FilesPath, moved);
        string? missing = null;
        await database.Open(handlers: WhenMissing((files, ct) =>
        {
            missing = files.Folder;
            return files.UseFolder(moved, ct);
        }));

        Assert.Equal(expected: database.FilesPath, actual: missing);
        Assert.Equal(expected: "typed", actual: await ReadFirst(database));

        // The path is not saved, so the option says it from now on.
        await database.Engine.DisposeAsync();
        await database.Open(filesFolder: moved);
        Assert.Equal(expected: "typed", actual: await ReadFirst(database));
    }

    [Fact]
    public async Task TheHostCanStartWithAnEmptyFolder()
    {
        await using var database = await CreateClosed();
        Directory.Delete(database.FilesPath, recursive: true);
        await database.Open(handlers: WhenMissing(static (files, ct) => files.CreateFolder(ct)));

        var page = await database.ReadPage(First);

        Assert.NotNull(page);
        Assert.Throws<DirectoryNotFoundException>(() => page.Image.OpenRead());
        var problem = Assert.Single(await database.FindProblems());
        Assert.Equal(expected: FileProblemKind.Missing, actual: problem.Problem);
        await database.Engine.DisposeAsync();
        await database.Open();
    }

    [Fact]
    public async Task AMissingFolderMustBeSettled()
    {
        await using var database = await CreateClosed();
        var moved = database.PathOf("moved");
        Directory.Move(database.FilesPath, moved);

        var ignored = WhenMissing(static (_, _) => Task.CompletedTask);
        var error = await Assert.ThrowsAsync<InvalidOperationException>(() => database.Open(handlers: ignored));

        Assert.Contains(nameof(OpenHandlers.OnFilesFolderMissing), error.Message, StringComparison.Ordinal);
        await database.Open(filesFolder: moved);
    }

    [Fact]
    public async Task TheFolderOfAnotherDatabaseIsRefused()
    {
        await using var other = await CreateClosed();
        await using var database = await CreateClosed();
        var asked = false;
        var handlers = WhenMissing(async (files, ct) =>
        {
            asked = true;
            await Assert.ThrowsAnyAsync<Exception>(() => files.CreateFolder(ct));
            await Assert.ThrowsAnyAsync<Exception>(() => files.UseFolder(other.FilesPath, ct));
            await files.UseFolder(database.FilesPath, ct);
        });

        await database.Open(filesFolder: other.FilesPath, handlers);

        Assert.True(asked);
        Assert.Equal(expected: "typed", actual: await ReadFirst(database));
        await other.Open();
        Assert.Equal(expected: "typed", actual: await ReadFirst(other));
    }

    [Fact]
    public async Task ADatabaseInMemoryHasATemporaryFolder()
    {
        await using var database = await CreateClosed();
        var options = new DatabaseOptions
        {
            Path = ":memory:",
        };
        await database.Open(options, TestHandlers.None);
        using (var changes = database.Year.NewChangeSet())
        {
            var files = await changes.GetFileSet(Ct);
            var image = await FileDatabase.Write(files.CreateFile("1.png"), "memory");
            changes.AddManualEntry(new Page(First, image));
            await changes.Save(Ct);
        }
        var page = await database.ReadPage(First);
        Assert.NotNull(page);
        Assert.Equal(expected: "memory", actual: await FileDatabase.Read(page.Image));

        await database.Year.DisposeAsync();
        await database.Engine.DisposeAsync();

        Assert.False(File.Exists(page.Image.FullPath));
        var withFolder = new DatabaseOptions
        {
            Path = ":memory:",
            FilesFolder = database.FilesPath,
        };
        await Assert.ThrowsAnyAsync<ArgumentException>(() => database.Open(withFolder, TestHandlers.None));
    }
}
