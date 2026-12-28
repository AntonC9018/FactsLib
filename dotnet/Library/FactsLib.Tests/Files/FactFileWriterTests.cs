namespace FactsLib.Tests;

/// <summary>Files that change sets write for manual entries, as in chapters 9 and 12 of the guide.</summary>
public sealed class FactFileWriterTests
{
    private static readonly PageKey First = new("ion.pdf", Number: 1);
    private static readonly PageKey Second = new("ion.pdf", Number: 2);

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Fact]
    public async Task AnEntryCanHaveANewFile()
    {
        await using var database = await FileDatabase.Create();
        using (var changes = database.Year.NewChangeSet())
        {
            var files = await changes.GetFileSet(Ct);
            await using var writer = files.CreateFile("pages/Popescu Ion.png");
            await writer.Stream.WriteAsync("edited"u8.ToArray(), Ct);
            var image = await writer.Complete(Ct);
            changes.AddManualEntry(new Page(First, image), note: "edited");
            await changes.Save(Ct);
        }

        var page = await database.ReadPage(First);

        Assert.NotNull(page);
        Assert.Null(page.Image.Folder);
        Assert.Equal(expected: "pages/Popescu Ion.png", actual: page.Image.Path);
        Assert.Equal(expected: 6, actual: page.Image.Size);
        Assert.Equal(expected: "edited", actual: await FileDatabase.Read(page.Image));
        var file = Assert.Single(database.ListWrittenFiles());
        Assert.Matches("^manual/[0-9]+/pages/0_Popescu Ion.png$", file);
    }

    [Fact]
    public async Task AStreamWriterCanCloseTheStream()
    {
        await using var database = await FileDatabase.Create();
        using var changes = database.Year.NewChangeSet();
        var files = await changes.GetFileSet(Ct);
        await using var writer = files.CreateFile("1.txt");
        await using (var text = new StreamWriter(writer.Stream))
        {
            await text.WriteAsync("știință");
        }

        var file = await writer.Complete(Ct);

        Assert.Equal(expected: "știință", actual: await FileDatabase.Read(file));
        Assert.Same(expected: file, actual: await writer.Complete(Ct));
        Assert.False(writer.Stream.CanWrite);
        Assert.Throws<ObjectDisposedException>(() => writer.Stream.WriteByte(1));
    }

    [Fact]
    public async Task WithoutCompleteTheFileIsDeleted()
    {
        await using var database = await FileDatabase.Create();
        using var changes = database.Year.NewChangeSet();
        var files = await changes.GetFileSet(Ct);
        var writer = files.CreateFile("1.png");
        await writer.Stream.WriteAsync(new byte[100_000], Ct);
        Assert.Single(database.ListWrittenFiles());

        await writer.DisposeAsync();

        Assert.Empty(database.ListWrittenFiles());
        await Assert.ThrowsAsync<ObjectDisposedException>(async () => await writer.Complete(Ct));
        Assert.Throws<ObjectDisposedException>(() => writer.Stream.WriteByte(1));
    }

    [Fact]
    public async Task CompleteFailsIfAWriteWasNotAwaited()
    {
        await using var database = await FileDatabase.Create();
        using var changes = database.Year.NewChangeSet();
        var files = await changes.GetFileSet(Ct);
        await using var writer = files.CreateFile("1.png");
        // It takes long enough that it is still running below.
        var write = writer.Stream.WriteAsync(new byte[200_000_000], Ct);

        await Assert.ThrowsAsync<InvalidOperationException>(async () => await writer.Complete(Ct));

        await write;
        var file = await writer.Complete(Ct);
        Assert.Equal(expected: 200_000_000, actual: file.Size);
    }

    [Fact]
    public async Task DisposingClosesTheWritersThatAreStillOpen()
    {
        await using var database = await FileDatabase.Create();
        var changes = database.Year.NewChangeSet();
        var files = await changes.GetFileSet(Ct);
        var writer = files.CreateFile("1.png");
        await writer.Stream.WriteAsync(new byte[10], Ct);

        changes.Dispose();

        Assert.Empty(database.ListWrittenFiles());
        await writer.DisposeAsync();
    }

    [Fact]
    public async Task DisposingReportsAFileThatWasStillBeingCompleted()
    {
        await using var database = await FileDatabase.Create();
        var changes = database.Year.NewChangeSet();
        var files = await changes.GetFileSet(Ct);
        var writer = files.CreateFile("1.png");
        await writer.Stream.WriteAsync(new byte[50_000_000], Ct);
        var completing = writer.Complete(Ct);

        var error = Assert.Throws<InvalidOperationException>(changes.Dispose);

        Assert.Contains(expectedSubstring: "Complete", actualString: error.Message);
        // It either ended before the change set was disposed, or found it disposed.
        await Record.ExceptionAsync(async () => await completing);
        Assert.Empty(database.ListWrittenFiles());
        await writer.DisposeAsync();
    }

    [Fact]
    public async Task DisposingDeletesTheFilesThatNoSavedEntryHas()
    {
        await using var database = await FileDatabase.Create();
        var changes = database.Year.NewChangeSet();
        var files = await changes.GetFileSet(Ct);
        var used = await FileDatabase.Write(files.CreateFile("1.png"), "used");
        await FileDatabase.Write(files.CreateFile("1.png"), "unused");
        changes.AddManualEntry(new Page(First, used));
        changes.AddManualEntry(new Page(Second, used));
        await changes.Save(Ct);
        // The host may still use both.
        Assert.Equal(expected: 2, actual: database.ListWrittenFiles().Length);

        changes.Dispose();

        var file = Assert.Single(database.ListWrittenFiles());
        Assert.EndsWith("/0_1.png", file, StringComparison.Ordinal);
        var second = await database.ReadPage(Second);
        Assert.Equal(expected: used, actual: second?.Image);
    }

    [Fact]
    public async Task ADisposedChangeSetTakesNoMoreFiles()
    {
        await using var database = await FileDatabase.Create();
        var changes = database.Year.NewChangeSet();
        var files = await changes.GetFileSet(Ct);
        await using var writer = files.CreateFile("1.png");
        changes.Dispose();

        Assert.Throws<ObjectDisposedException>(() => files.CreateFile("2.png"));
        Assert.Throws<ObjectDisposedException>(() => writer.Stream.WriteByte(1));
        await Assert.ThrowsAsync<ObjectDisposedException>(async () => await writer.Complete(Ct));
        await writer.DisposeAsync();
        Assert.Empty(database.ListWrittenFiles());
    }

    [Theory]
    [InlineData("a?.png")]
    [InlineData("pages/../1.png")]
    [InlineData("NUL.txt")]
    [InlineData("a.")]
    public async Task ANameThatSomeSystemRefusesIsRefused(string name)
    {
        await using var database = await FileDatabase.Create();
        using var changes = database.Year.NewChangeSet();
        var files = await changes.GetFileSet(Ct);

        Assert.Throws<ArgumentException>(() => files.CreateFile(name));
    }

    [Fact]
    public async Task ANameCannotBeAFileAndAFolder()
    {
        await using var database = await FileDatabase.Create();
        using var changes = database.Year.NewChangeSet();
        var files = await changes.GetFileSet(Ct);
        await FileDatabase.Write(files.CreateFile("0_a"), "a");

        // The first file is "0_0_a" on disk.
        Assert.Throws<EngineFileException>(() => files.CreateFile("0_0_a/b"));
    }

    [Fact]
    public async Task OnlyAFileOfTheSameChangeSetIsAccepted()
    {
        await using var database = await FileDatabase.Create();
        database.WriteScan(name: "ion.pdf", text: "ion");
        var input = await database.Year.InputFile(database.Scans, "ion.pdf", Ct);
        using var other = database.Year.NewChangeSet();
        var otherFiles = await other.GetFileSet(Ct);
        var foreign = await FileDatabase.Write(otherFiles.CreateFile("1.png"), "other");
        using var changes = database.Year.NewChangeSet();

        Assert.Throws<ArgumentException>(() => changes.AddManualEntry(new Page(First, input)));
        Assert.Throws<ArgumentException>(() => changes.AddManualEntry(new Page(First, foreign)));
        Assert.Throws<ArgumentException>(() => other.Record(new Page(First, foreign)));
        other.AddManualEntry(new Page(First, foreign));
    }

    [Fact]
    public async Task ACopyIsAFileOfItsOwn()
    {
        await using var database = await FileDatabase.Create();
        database.WriteScan(name: "ion.pdf", text: "ion");
        var input = await database.Year.InputFile(database.Scans, "ion.pdf", Ct);
        using (var changes = database.Year.NewChangeSet())
        {
            var files = await changes.GetFileSet(Ct);
            var copy = await files.CopyFile(input, "copy.png", Ct);
            var again = await files.CopyFile(copy, "again.png", Ct);
            changes.AddManualEntry(new Page(First, copy));
            changes.AddManualEntry(new Page(Second, again));
            await changes.Save(Ct);
        }

        File.Delete(input.FullPath);

        foreach (var key in new[] { First, Second })
        {
            var page = await database.ReadPage(key);
            Assert.NotNull(page);
            Assert.Equal(expected: input.Hash, actual: page.Image.Hash);
            Assert.Equal(expected: "ion", actual: await FileDatabase.Read(page.Image));
        }
    }

    [Fact]
    public async Task AFileWithOtherContentIsNotCopied()
    {
        await using var database = await FileDatabase.Create();
        database.WriteScan(name: "ion.pdf", text: "ion");
        var input = await database.Year.InputFile(database.Scans, "ion.pdf", Ct);
        // The size and time are the same.
        database.WriteScan(name: "ion.pdf", text: "ana");
        using var changes = database.Year.NewChangeSet();
        var files = await changes.GetFileSet(Ct);

        await Assert.ThrowsAsync<EngineFileException>(() => files.CopyFile(input, "copy.png", Ct));

        Assert.Empty(database.ListWrittenFiles());
        var stopped = new CancellationToken(canceled: true);
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() =>
            files.CopyFile(input, "copy.png", stopped));
    }

    [Fact]
    public async Task ACopyFromAFolderWithoutAPathFails()
    {
        await using var database = await FileDatabase.Create();
        database.WriteScan(name: "ion.pdf", text: "ion");
        await database.RecordScan("ion.pdf");
        await using var year = await database.OpenPartition(scansPath: null);
        await using var pdfs = year.QueryAllCurrent<Pdf>(Ct);
        var pdf = await pdfs
            .Select(static pdf => pdf.GetValue())
            .SingleAsync(Ct);
        using var changes = year.NewChangeSet();
        var files = await changes.GetFileSet(Ct);

        Assert.Throws<InputFileException>(() => pdf.File.OpenRead());
        await Assert.ThrowsAsync<InputFileException>(() => files.CopyFile(pdf.File, "copy.png", Ct));
    }
}
