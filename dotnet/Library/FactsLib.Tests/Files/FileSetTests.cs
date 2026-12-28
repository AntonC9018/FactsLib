namespace FactsLib.Tests;

/// <summary>When a change set asks the database for the folder of its files, as in chapter 9 of the guide.</summary>
public sealed class FileSetTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Fact]
    public async Task OnlyTheFirstCallUsesTheDatabase()
    {
        await using var database = await FileDatabase.Create();
        using var changes = database.Year.NewChangeSet();
        var files = await changes.GetFileSet(Ct);
        await FileDatabase.Write(files.CreateFile("1.png"), "first");

        // Everything that needs the database would wait now.
        using (new WriteLock(database.DatabasePath))
        {
            var again = changes.GetFileSet(Ct);
            Assert.True(again.IsCompletedSuccessfully);
            Assert.Same(expected: files, actual: await again);
            await FileDatabase.Write(files.CreateFile("2.png"), "second");
        }

        var written = database.ListWrittenFiles();
        Assert.Equal(expected: 2, actual: written.Length);
        Assert.Single(written.Select(Path.GetDirectoryName).Distinct());
    }

    [Fact]
    public async Task AFailedCallCanBeRepeated()
    {
        await using var database = await FileDatabase.Create();
        await database.Engine.DisposeAsync();
        var options = new DatabaseOptions
        {
            Path = database.DatabasePath,
            BusyTimeout = TimeSpan.FromMilliseconds(1),
        };
        await database.Open(options, TestHandlers.None);
        using var changes = database.Year.NewChangeSet();
        using (new WriteLock(database.DatabasePath))
        {
            await Assert.ThrowsAnyAsync<DatabaseException>(async () => await changes.GetFileSet(Ct));
        }

        var files = await changes.GetFileSet(Ct);

        await FileDatabase.Write(files.CreateFile("1.png"), "typed");
        Assert.Single(database.ListWrittenFiles());
    }

    [Fact]
    public async Task ACancelledCallCanBeRepeated()
    {
        await using var database = await FileDatabase.Create();
        using var changes = database.Year.NewChangeSet();
        using var cancel = new CancellationTokenSource();
        Task<FileSet> stopped;
        using (new WriteLock(database.DatabasePath))
        {
            stopped = changes.GetFileSet(cancel.Token)
                .AsTask();
            await cancel.CancelAsync();
        }
        // SQLite does not stop waiting for a lock. If it waited already, the call still succeeds.
        var error = await Record.ExceptionAsync(() => stopped);
        Assert.True(error is null or OperationCanceledException);

        var files = await changes.GetFileSet(Ct);

        await FileDatabase.Write(files.CreateFile("1.png"), "typed");
        Assert.Single(database.ListWrittenFiles());
    }

    [Fact]
    public async Task ASavedChangeSetTakesNoMoreFiles()
    {
        await using var database = await FileDatabase.Create();
        using var changes = database.Year.NewChangeSet();
        var files = await changes.GetFileSet(Ct);
        await changes.Save(Ct);

        Assert.Throws<InvalidOperationException>(() => files.CreateFile("1.png"));
    }

    [Fact]
    public async Task ADisposedChangeSetHasNoFileSet()
    {
        await using var database = await FileDatabase.Create();
        var changes = database.Year.NewChangeSet();
        await changes.GetFileSet(Ct);
        changes.Dispose();

        await Assert.ThrowsAsync<ObjectDisposedException>(async () => await changes.GetFileSet(Ct));
    }
}
