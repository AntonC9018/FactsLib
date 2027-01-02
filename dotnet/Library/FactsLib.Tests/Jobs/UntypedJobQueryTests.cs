namespace FactsLib.Tests;

/// <summary>Querying the jobs, attempts and lineage of rules that use ids instead of generated code.</summary>
public sealed class UntypedJobQueryTests
{
    private static readonly JobStates AllStates =
        JobStates.UpToDate | JobStates.PotentiallyAffected | JobStates.Stale;

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    /// <summary>A rule that copies each page, and one that counts all of them.</summary>
    private sealed class Ids
    {
        internal Ids(FactsBuilder facts)
        {
            var page = facts.AddKind("Page");
            Page = page;
            Number = page.AddProperty<int>("Number", PropertyFlags.Key);
            Text = page.AddProperty<string>("Text");

            var copy = facts.AddKind("Copy");
            Copy = copy;
            CopyNumber = copy.AddProperty<int>("Number", PropertyFlags.Key);
            CopyText = copy.AddProperty<string>("Text");

            var total = facts.AddKind("Total");
            Total = total;
            TotalId = total.AddProperty<int>("Id", PropertyFlags.Key);
            Count = total.AddProperty<int>("Count");

            var copyRule = facts.Rule()
                .Producing(copy)
                .Create("copy", version: 1);
            CopyRule = copyRule;
            CopyPage = copyRule.Anchor("Page", page);

            var countRule = facts.Rule()
                .Producing(total)
                .Create("count", version: 1);
            CountRule = countRule;
            Copies = countRule.LookupSet("Copies", copy);
        }

        internal FactKind Page { get; }
        internal PropertyId<int> Number { get; }
        internal PropertyId<string> Text { get; }
        internal FactKind Copy { get; }
        internal PropertyId<int> CopyNumber { get; }
        internal PropertyId<string> CopyText { get; }
        internal FactKind Total { get; }
        internal PropertyId<int> TotalId { get; }
        internal PropertyId<int> Count { get; }
        internal Rule CopyRule { get; }
        internal InputId CopyPage { get; }
        internal Rule CountRule { get; }
        internal InputSetId Copies { get; }
    }

    private static async Task<RuleDatabase<Ids>> CreateDatabase()
    {
        var database = await RuleDatabase<Ids>.Create(static facts => new Ids(facts));
        await RecordPage(database, number: 1, "one");
        await RecordPage(database, number: 2, "two");
        return database;
    }

    private static async Task RecordPage(RuleDatabase<Ids> database, int number, string text)
    {
        var ids = database.Declarations;
        var page = ids.Page.NewFact()
            .Set(ids.Number, number)
            .Set(ids.Text, text);
        using var changes = database.Partition.NewChangeSet();
        changes.Record(page);
        await changes.Save(Ct);
    }

    private static Task RunAll(RuleDatabase<Ids> database)
    {
        var ids = database.Declarations;
        return database.RunOnce(
            ids.CopyRule.RunWith(CopyAll, chunkSize: 10),
            ids.CountRule.RunWith(CountAll, chunkSize: 10));

        Task CopyAll(Chunk chunk, CancellationToken ct)
        {
            foreach (var job in chunk.Jobs)
            {
                var page = job.GetInput(ids.CopyPage);
                var number = page.GetValue(ids.Number);
                var text = page.GetValue(ids.Text);
                var copy = ids.Copy.NewFact()
                    .Set(ids.CopyNumber, number)
                    .Set(ids.CopyText, text);
                job.Complete(copy);
            }
            return Task.CompletedTask;
        }

        Task CountAll(Chunk chunk, CancellationToken ct)
        {
            foreach (var job in chunk.Jobs)
            {
                var copies = job.GetInputSet(ids.Copies);
                var total = ids.Total.NewFact()
                    .Set(ids.TotalId, 0)
                    .Set(ids.Count, copies.Count);
                job.Complete(total);
            }
            return Task.CompletedTask;
        }
    }

    private static async Task<List<string>> Print<T>(QueryResult<T> result)
    {
        await using (result)
        {
            return await result
                .Select(static row => row!.ToString()!)
                .ToListAsync(Ct);
        }
    }

    [Fact]
    public async Task JobsAreFilteredByTheIdsOfTheKey()
    {
        await using var database = await CreateDatabase();
        var (ids, year) = (database.Declarations, database.Partition);
        await RunAll(database);
        await RecordPage(database, number: 2, "second");
        var second = ids.Number.EqualTo(2);

        Assert.Equal(
            expected: ["copy(1): UpToDate", "copy(2): Stale"],
            actual: await Print(year.QueryJobs(ids.CopyRule, AllStates, Ct)));
        Assert.Equal(
            expected: ["copy(2): Stale"],
            actual: await Print(year.QueryJobs(ids.CopyRule, AllStates, second, Ct)));
        Assert.Equal(
            expected: ["copy(2): Stale"],
            actual: await Print(year.QueryJobDetails(ids.CopyRule, AllStates, second, Ct)));

        await using var jobs = year.QueryJobDetails(ids.CopyRule, JobStates.Stale, Ct);
        var job = await jobs.SingleAsync(Ct);
        var change = Assert.Single(job.Changes);
        Assert.NotNull(change.Before);
        Assert.NotNull(change.After);
        Assert.Equal(expected: "two", actual: change.Before.Value.GetValue(ids.Text));
        Assert.Equal(expected: "second", actual: change.After.Value.GetValue(ids.Text));
    }

    [Fact]
    public async Task ARuleWithoutAnAnchorHasOneJob()
    {
        await using var database = await CreateDatabase();
        var (ids, year) = (database.Declarations, database.Partition);
        await RunAll(database);

        await using (var jobs = year.QueryJobs(ids.CountRule, JobStates.UpToDate, Ct))
        {
            var job = await jobs.SingleAsync(Ct);
            Assert.Equal(expected: "count", actual: job.Job.ToString());
            Assert.Null(job.Job.Key);
        }

        var filter = ids.Number.EqualTo(1);
        Assert.Throws<ArgumentException>(() => year.QueryJobs(ids.CountRule, JobStates.UpToDate, filter, Ct));
        Assert.Throws<ArgumentException>(() => year.QueryAttempts(ids.CountRule, filter, Ct));
    }

    [Fact]
    public async Task AttemptsAreFilteredByTheIdsOfTheKey()
    {
        await using var database = await CreateDatabase();
        var (ids, year) = (database.Declarations, database.Partition);
        await RunAll(database);
        await RecordPage(database, number: 2, "second");
        await RunAll(database);
        var second = ids.Number.EqualTo(2);

        Assert.Equal(expected: 3, actual: (await Print(year.QueryAttempts(ids.CopyRule, Ct))).Count);
        Assert.Equal(expected: 2, actual: (await Print(year.QueryAttempts(ids.CopyRule, second, Ct))).Count);
        Assert.Equal(expected: 3, actual: (await Print(year.QueryAttemptDetails(ids.CopyRule, Ct))).Count);
        await using var attempts = year.QueryAttemptDetails(ids.CopyRule, second, Ct);
        var found = await attempts.ToListAsync(Ct);
        Assert.Equal(expected: 2, actual: found.Count);
        Assert.True(found[0].Reasons.InputsChanged);
        var change = Assert.Single(found[0].Changes);
        Assert.Equal(expected: "Page", actual: change.Name);
        Assert.True(found[1].Reasons.NeverRan);
        Assert.Empty(found[1].Changes);
    }

    [Fact]
    public async Task TheLineageOfAFactWithoutAClass()
    {
        await using var database = await CreateDatabase();
        var ids = database.Declarations;
        await RunAll(database);
        FactKey key = ids.Total.NewKey()
            .Set(ids.TotalId, 0);

        using var graph = await database.Partition.QueryLineage(key, Ct);

        Assert.NotNull(graph);
        Assert.Equal(expected: 2, actual: graph.Start.Fact.GetValue(ids.Count));
        Assert.Equal(
            expected: ["copy(1)", "copy(2)", "count"],
            actual: graph.Jobs.Select(static job => job.ToString()));
        var count = graph.Start.MadeBy;
        Assert.NotNull(count);
        var copies = Assert.Single(count.Reads);
        Assert.Equal(expected: "Copies: Copy(1), Copy(2)", actual: copies.ToString());
    }
}
