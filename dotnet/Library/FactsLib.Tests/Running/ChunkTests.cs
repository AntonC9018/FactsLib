namespace FactsLib.Tests;

/// <summary>What a job can report, and what happens to it when its chunk ends.</summary>
public sealed class ChunkTests : IAsyncLifetime
{
    private RuleDatabase<ThesisRules> _database = null!;
    private Run _run = null!;
    private Frontier<SplitInputs, ScanPage[]> _frontier = null!;

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    public async ValueTask InitializeAsync()
    {
        _database = await ThesisRules.CreateDatabase(busyTimeout: TimeSpan.Zero);
        await _database.Record(new Scan("ada.pdf", PageCount: 1));
        await _database.Record(new Scan("bob.pdf", PageCount: 1));
        await _database.Record(new Scan("ion.pdf", PageCount: 1));
        _run = await _database.Partition.StartRun(Ct);
        _frontier = await _run.Frontier(_database.Declarations.Split, Ct);
    }

    public async ValueTask DisposeAsync()
    {
        await _database.DisposeAsync();
    }

    [Fact]
    public async Task InputsAreReadableOnlyUntilTheChunkEnds()
    {
        var chunk = await Claim();
        await using (chunk)
        {
            var job = chunk.Jobs[0];
            var pdf = job.Inputs.Pdf;
            var path = pdf.Path;
            Assert.Equal(expected: "ada.pdf", actual: path.GetValue());
            await chunk.Finish(Ct);

            AssertEnded(() => path.GetValue());
            AssertEnded(() => _ = pdf.PageCount);
            AssertEnded(() => _ = job.Inputs.Pdf);
            AssertEnded(() => job.Complete([]));
            AssertEnded(() => job.Fail("late"));
        }

        void AssertEnded(Action action)
        {
            var error = Assert.Throws<ObjectDisposedException>(action);
            Assert.Equal(expected: "The chunk has ended.", actual: error.Message);
        }
    }

    [Fact]
    public async Task ALeftChunkKeepsTheResultsSoFarAndCancelsTheOthers()
    {
        await using (var chunk = await Claim())
        {
            chunk.Jobs[0].Complete([Page("ada.pdf")]);
            chunk.Jobs[1].Fail("broken");
        }

        AssertEndings(SavedEnding.Accepted, SavedEnding.Failed, SavedEnding.Cancelled);
        Assert.Single(await _database.ReadCurrent<ScanPage>());
    }

    [Fact]
    public async Task TheFirstResultOrFailureIsFinal()
    {
        await using var chunk = await Claim();
        chunk.Jobs[0].Complete([Page("ada.pdf")]);
        Assert.Throws<InvalidOperationException>(() => chunk.Jobs[0].Complete([]));
        Assert.Throws<InvalidOperationException>(() => chunk.Jobs[0].Fail("changed my mind"));
        chunk.Jobs[1].Fail("broken");
        Assert.Throws<InvalidOperationException>(() => chunk.Jobs[1].Complete([]));
        chunk.Jobs[2].Complete([]);
        await chunk.Finish(Ct);

        AssertEndings(SavedEnding.Accepted, SavedEnding.Failed, SavedEnding.Accepted);
        Assert.Equal(expected: [Page("ada.pdf")], actual: await _database.ReadCurrent<ScanPage>());
    }

    [Fact]
    public async Task AJobWithoutAFileInItsOutputCannotCreateOne()
    {
        await using var chunk = await Claim();

        Assert.Throws<InvalidOperationException>(() => chunk.Jobs[0].CreateFile("1.png"));

        await chunk.Finish(Ct);
    }

    [Fact]
    public async Task ARefusedResultLeavesTheJobOpen()
    {
        await using var chunk = await Claim();
        var job = chunk.Jobs[0];

        Assert.Throws<ArgumentException>(() => job.Complete([Page("ada.pdf"), Page("ada.pdf")]));
        Assert.Throws<ArgumentNullException>(() => job.Complete(null!));
        Assert.Throws<ArgumentNullException>(() => job.Complete([null!]));
        Assert.Throws<ArgumentNullException>(() => job.Fail((Exception) null!));

        job.Complete([Page("ada.pdf")]);
        await chunk.Finish(Ct);
        Assert.Single(await _database.ReadCurrent<ScanPage>());
    }

    [Fact]
    public async Task AFailureCanHaveTextThatIsNotValidUnicode()
    {
        await using var chunk = await Claim();
        chunk.Jobs[0].Fail("bad \uD800 text", new InvalidOperationException());
        await chunk.Finish(Ct);

        var attempt = _database.ReadAttempts()[0];
        Assert.Equal(expected: "bad \uFFFD text", actual: attempt.Message);
        Assert.StartsWith("System.InvalidOperationException", attempt.Details, StringComparison.Ordinal);
    }

    [Fact]
    public async Task OnlyOneChunkIsOpen()
    {
        await using (var chunk = await Claim(maxJobs: 1))
        {
            await Assert.ThrowsAsync<InvalidOperationException>(() => _frontier.Claim(maxJobs: 1, Ct));
            await Assert.ThrowsAsync<InvalidOperationException>(() => _run.Finish(Ct));
            await chunk.Finish(Ct);
        }
        await using var next = await Claim(maxJobs: 1);
        Assert.Single(next.Jobs);
    }

    [Fact]
    public async Task FinishCanBeRepeatedIfTheDatabaseWasBusy()
    {
        await using (var chunk = await Claim())
        {
            chunk.Jobs[0].Complete([Page("ada.pdf")]);
            using (new WriteLock(_database.Path))
            {
                await Assert.ThrowsAsync<DatabaseException>(() => chunk.Finish(Ct));
            }
            chunk.Jobs[1].Complete([Page("bob.pdf")]);
            await chunk.Finish(Ct);
        }

        AssertEndings(SavedEnding.Accepted, SavedEnding.Accepted, SavedEnding.Failed);
    }

    [Fact]
    public async Task ARunRefusesEverythingAfterResultsWereLost()
    {
        var chunk = await Claim();
        chunk.Jobs[0].Complete([Page("ada.pdf")]);
        using (new WriteLock(_database.Path))
        {
            // Does not throw, so that it does not hide an exception of the host.
            await chunk.DisposeAsync();
        }

        await AssertLost(() => _frontier.Claim(maxJobs: 1, Ct));
        await AssertLost(() => _run.Frontier(_database.Declarations.Classify, Ct));
        await AssertLost(() => _run.Finish(Ct));
        await _run.DisposeAsync();
        AssertEndings(SavedEnding.Cancelled, SavedEnding.Cancelled, SavedEnding.Cancelled);

        static async Task AssertLost(Func<Task> call)
        {
            var error = await Assert.ThrowsAsync<InvalidOperationException>(call);
            Assert.Equal(
                expected: "The results of the last chunk could not be saved when it was disposed.",
                actual: error.Message);
            Assert.IsType<DatabaseException>(error.InnerException);
        }
    }

    [Fact]
    public async Task DisposingARunReportsLostResultsThatNoCallReported()
    {
        var chunk = await Claim();
        chunk.Jobs[0].Complete([Page("ada.pdf")]);
        using (new WriteLock(_database.Path))
        {
            await chunk.DisposeAsync();
        }

        var error = await Assert.ThrowsAsync<InvalidOperationException>(async () => await _run.DisposeAsync());

        Assert.Equal(
            expected: "The results of the last chunk could not be saved when it was disposed.",
            actual: error.Message);
        Assert.IsType<DatabaseException>(error.InnerException);
        await _run.DisposeAsync();
    }

    [Fact]
    public async Task DisposingARunReportsAForgottenChunk()
    {
        var chunk = await Claim();
        chunk.Jobs[0].Complete([Page("ada.pdf")]);

        var error = await Assert.ThrowsAsync<InvalidOperationException>(async () => await _run.DisposeAsync());

        Assert.Equal(
            expected: "A chunk was still open when its run was disposed. Its results are lost.",
            actual: error.Message);
        Assert.Empty(await _database.ReadCurrent<ScanPage>());
        AssertEndings(SavedEnding.Cancelled, SavedEnding.Cancelled, SavedEnding.Cancelled);
        Assert.Throws<ObjectDisposedException>(() => chunk.Jobs[1].Complete([]));
    }

    [Fact]
    public async Task AChunkOutlivesItsFrontier()
    {
        await using var chunk = await Claim();
        await _frontier.DisposeAsync();
        chunk.Jobs[0].Complete([Page("ada.pdf")]);
        await chunk.Finish(Ct);
        Assert.Single(await _database.ReadCurrent<ScanPage>());
    }

    private async Task<ClaimedChunk<SplitInputs, ScanPage[]>> Claim(int maxJobs = 10)
    {
        var chunk = await _frontier.Claim(maxJobs, Ct);
        Assert.NotNull(chunk);
        return chunk;
    }

    private static ScanPage Page(string pdf) => new(new PageKey(pdf, 1), "text");

    private void AssertEndings(params SavedEnding?[] expected)
    {
        var endings = _database.ReadAttempts()
            .ConvertAll(static attempt => attempt.Ending);
        Assert.Equal(expected: expected, actual: endings);
    }
}
