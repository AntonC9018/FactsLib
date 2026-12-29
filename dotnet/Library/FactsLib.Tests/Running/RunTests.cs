using System.Runtime.InteropServices;

namespace FactsLib.Tests;

/// <summary>Runs, and a loop of one's own as in chapter 13 of the guide.</summary>
public sealed class RunTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Fact]
    public async Task ALoopOfItsOwnDoesWhatExecuteAllDoes()
    {
        await using var database = await ThesisRules.CreateDatabase();
        var rules = database.Declarations;
        await database.Record(new Scan("ion.pdf", PageCount: 3));

        await using (var run = await database.Partition.StartRun(Ct))
        {
            await using (var frontier = await run.Frontier(rules.Split, Ct))
            {
                while (await frontier.Claim(maxJobs: 1, Ct) is { } chunk)
                {
                    await using (chunk)
                    {
                        await ThesisJobs.Split(chunk, Ct);
                        await chunk.Finish(Ct);
                    }
                }
            }
            await using (var frontier = await run.Frontier(rules.Classify, Ct))
            {
                var chunkSizes = new List<int>();
                while (await frontier.Claim(maxJobs: 2, Ct) is { } chunk)
                {
                    await using (chunk)
                    {
                        chunkSizes.Add(chunk.Jobs.Count);
                        await ThesisJobs.Classify(chunk, Ct);
                        await chunk.Finish(Ct);
                    }
                }
                Assert.Equal(expected: [2, 1], actual: chunkSizes);
            }
            await run.Finish(Ct);
        }

        Assert.Equal(expected: 3, actual: (await database.ReadCurrent<Classification>()).Count);
        Assert.Equal(expected: [SavedRunEnding.Finished], actual: database.ReadRuns());
    }

    [Fact]
    public async Task ARuleThatRunsTooEarlyFindsItsJobsBlocked()
    {
        await using var database = await ThesisRules.CreateDatabase();
        var rules = database.Declarations;
        await database.Record(new Scan("ion.pdf", PageCount: 1));
        await database.RunOnce(
            rules.Split.RunWith(ThesisJobs.Split, chunkSize: 1),
            rules.Classify.RunWith(static (_, _) => Task.CompletedTask, chunkSize: 1));
        await database.Record(new Scan("ion.pdf", PageCount: 2));

        await using var run = await database.Partition.StartRun(Ct);
        await using var frontier = await run.Frontier(rules.Classify, Ct);
        Assert.Null(await frontier.Claim(maxJobs: 10, Ct));
    }

    [Fact]
    public async Task APartitionHasOneOpenRun()
    {
        await using var database = await ThesisRules.CreateDatabase();
        await using (var run = await database.Partition.StartRun(Ct))
        {
            var error = await Assert.ThrowsAsync<RunAlreadyOpenException>(() => database.Partition.StartRun(Ct));
            Assert.Equal(expected: run.Id, actual: error.Run);

            await using var other = await database.OpenOtherPartition();
            await using var otherRun = await other.StartRun(Ct);
            Assert.NotEqual(expected: run.Id, actual: otherRun.Id);
        }
        await using var next = await database.Partition.StartRun(Ct);
    }

    [Fact]
    public async Task AFinishedRunRefusesEverythingElse()
    {
        await using var database = await ThesisRules.CreateDatabase();
        await using var run = await database.Partition.StartRun(Ct);
        await run.Finish(Ct);

        await Assert.ThrowsAsync<InvalidOperationException>(() => run.Finish(Ct));
        await Assert.ThrowsAsync<InvalidOperationException>(() => run.Frontier(database.Declarations.Split, Ct));
    }

    [Fact]
    public async Task ADisposedRunRefusesEverything()
    {
        await using var database = await ThesisRules.CreateDatabase();
        var run = await database.Partition.StartRun(Ct);
        await run.DisposeAsync();
        await run.DisposeAsync();

        var error = await Assert.ThrowsAsync<ObjectDisposedException>(() => run.Finish(Ct));
        Assert.Equal(expected: "The run was disposed.", actual: error.Message);
        Assert.Equal(expected: [SavedRunEnding.Cancelled], actual: database.ReadRuns());
    }

    [Fact]
    public async Task ARunRefusesRulesOfOtherDeclarations()
    {
        await using var database = await ThesisRules.CreateDatabase();
        var others = new ThesisRules(new FactsBuilder());
        await using var run = await database.Partition.StartRun(Ct);

        await Assert.ThrowsAsync<ArgumentException>(() => run.Frontier(others.Split, Ct));
    }

    [Fact]
    public async Task DisposingARunThrowsIfItCannotBeCancelled()
    {
        await using var database = await ThesisRules.CreateDatabase(busyTimeout: TimeSpan.Zero);
        var run = await database.Partition.StartRun(Ct);
        using (new WriteLock(database.Path))
        {
            await Assert.ThrowsAsync<DatabaseException>(async () => await run.DisposeAsync());
        }
        Assert.Equal(expected: [null], actual: database.ReadRuns());

        await using var next = await database.Partition.StartRun(Ct);
        Assert.Equal(expected: [SavedRunEnding.Interrupted, null], actual: database.ReadRuns());
    }

    [Fact]
    public async Task TheNextRunOffersTheJobsOfAnInterruptedOneAgain()
    {
        var database = await ThesisRules.CreateDatabase();
        try
        {
            await database.Record(new Scan("ion.pdf", PageCount: 1));
            string copy;
            await using (var run = await database.Partition.StartRun(Ct))
            {
                await using var frontier = await run.Frontier(database.Declarations.Split, Ct);
                await using var chunk = await frontier.Claim(maxJobs: 1, Ct);
                copy = database.CopyAsAfterCrash();
            }

            database = await database.OpenCopy(copy, static facts => new ThesisRules(facts));
            var rules = database.Declarations;
            await database.RunOnce(
                rules.Split.RunWith(ThesisJobs.Split, chunkSize: 1),
                rules.Classify.RunWith(ThesisJobs.Classify, chunkSize: 1));
            var endings = database.ReadAttempts()
                .Select(static attempt => attempt.Ending);
            Assert.Equal(
                expected: [SavedEnding.Interrupted, SavedEnding.Accepted, SavedEnding.Accepted],
                actual: endings);
        }
        finally
        {
            await database.DisposeAsync();
        }
    }

    [Fact]
    public async Task ALockFileThatCannotBeUsedIsNamed()
    {
        await using var database = await ThesisRules.CreateDatabase();
        var folder = $"{database.Path}.facts";
        await File.WriteAllTextAsync(folder, "in the way", Ct);
        var error = await Assert.ThrowsAsync<EngineFileException>(() => database.Partition.StartRun(Ct));
        Assert.Contains("rules.db.facts", error.Path, StringComparison.Ordinal);
        var code = error.OsErrorCode.ValueOrThrow;
        Assert.EndsWith(Marshal.GetPInvokeErrorMessage(code.Value), error.Message, StringComparison.Ordinal);

        File.Delete(folder);
        await using var run = await database.Partition.StartRun(Ct);
    }

    [Fact]
    public async Task DisposingAPartitionNamesAPassThatWasNotAwaited()
    {
        await using var database = await ThesisRules.CreateDatabase();
        var rules = database.Declarations;
        await database.Record(new Scan("ion.pdf", PageCount: 1));
        var started = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var released = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var run = await database.Partition.StartRun(Ct);
        var options = new ExecuteAllOptions
        {
            Rules =
            [
                rules.Split.RunWith(
                    (_, _) =>
                    {
                        started.SetResult();
                        return released.Task;
                    },
                    chunkSize: 1),
            ],
            WithoutRules = [rules.Classify],
        };
        var pass = run.ExecuteAll(options, Ct);
        await started.Task;

        // The function of the rule did not return, so this must not wait for it.
        var error = await Assert.ThrowsAsync<InvalidOperationException>(
            async () => await database.Partition.DisposeAsync());
        Assert.Equal(
            expected: "`ExecuteAll` was still running when the partition was disposed. Did you forget to await it?",
            actual: error.Message);

        released.SetResult();
        await Assert.ThrowsAsync<ObjectDisposedException>(() => pass);
        var attempt = Assert.Single(database.ReadAttempts());
        Assert.Equal(expected: SavedEnding.Cancelled, actual: attempt.Ending);
        Assert.Equal(expected: [SavedRunEnding.Cancelled], actual: database.ReadRuns());
    }
}
