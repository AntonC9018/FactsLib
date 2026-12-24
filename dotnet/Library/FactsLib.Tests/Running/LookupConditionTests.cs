using System.Linq.Expressions;

namespace FactsLib.Tests;

public readonly record struct SampleKey(string Group, int Number);

[FactKind]
public sealed record Sample(
    [FactKey] int Id,
    SampleKey Key,
    DocType Type,
    long Big,
    bool Flag,
    Guid Token,
    DateTimeOffset At,
    Hash<string> Digest,
    Fingerprint<string> Print,
    FileContent File,
    string? Note,
    UnsignedCode Unsigned = UnsignedCode.None,
    LongCode Long = LongCode.None);

public enum UnsignedCode : uint
{
    None = 0,
    Greatest = uint.MaxValue,
}

public enum LongCode : ulong
{
    None = 0,
    Greatest = ulong.MaxValue,
}

[FactKind]
public sealed record SampleResult([FactKey] int Id, int Found);

public sealed record SampleInputs(Sample Anchor, Sample Found);

/// <summary>What a condition of a lookup can compare.</summary>
public sealed class LookupConditionTests
{
    private static readonly Guid Token = Guid.Parse("6f0a0d55-6d3b-4f6b-8f55-0f8d1f6d1f01");

    /// <summary>The first and second sample differ in every property.</summary>
    private static readonly Sample First = NewSample(id: 1, "first", DateTimeOffset.UnixEpoch) with
    {
        Type = DocType.Title,
        Big = long.MaxValue,
        Flag = true,
        Token = Token,
        Note = "first",
        Unsigned = UnsignedCode.Greatest,
        Long = LongCode.Greatest,
    };

    private static readonly Sample Second = NewSample(id: 2, "second", DateTimeOffset.MaxValue);

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    private static Sample NewSample(int id, string text, DateTimeOffset at)
    {
        var bytes = System.Text.Encoding.UTF8.GetBytes(text);
        var hash = Hash.Of(bytes);
        var file = new FileContent(folder: null, $"{text}.pdf", bytes.Length, DateTimeOffset.UnixEpoch, hash);
        var key = new SampleKey(text, Number: id);
        var digest = Hash.Of(text);
        var print = Fingerprint.Of(text);
        return new Sample(
            id,
            key,
            DocType.Other,
            Big: -1,
            Flag: false,
            Guid.Empty,
            at,
            digest,
            print,
            file,
            Note: null);
    }

    [Fact]
    public async Task AConditionComparesWithAnInput()
    {
        // Each sample finds itself, so exactly one fact matches.
        await AssertFound(static (i, s) => s.Id == i.Anchor.Id, first: 1, second: 2);
        await AssertFound(static (i, s) => i.Anchor.Id == s.Id, first: 1, second: 2);
        await AssertFound(static (i, s) => s.Key == i.Anchor.Key, first: 1, second: 2);
        await AssertFound(
            static (i, s) => s.Key.Group == i.Anchor.Key.Group && s.Key.Number == i.Anchor.Key.Number,
            first: 1,
            second: 2);
        await AssertFound(static (i, s) => s.Type == i.Anchor.Type, first: 1, second: 2);
        await AssertFound(static (i, s) => s.Big == i.Anchor.Big, first: 1, second: 2);
        await AssertFound(static (i, s) => s.Flag == i.Anchor.Flag, first: 1, second: 2);
        await AssertFound(static (i, s) => s.Token == i.Anchor.Token, first: 1, second: 2);
        await AssertFound(static (i, s) => s.At == i.Anchor.At, first: 1, second: 2);
        await AssertFound(static (i, s) => s.Digest == i.Anchor.Digest, first: 1, second: 2);
        await AssertFound(static (i, s) => s.Print == i.Anchor.Print, first: 1, second: 2);
        await AssertFound(static (i, s) => s.File.Hash == i.Anchor.File.Hash, first: 1, second: 2);
        // The second has no note, and a missing value matches nothing.
        await AssertFound(static (i, s) => s.Note == i.Anchor.Note, first: 1, second: null);
    }

    [Fact]
    public async Task AConditionComparesWithAValue()
    {
        var number = 1;
        var type = DocType.Title;
        await AssertFound((_, s) => s.Key.Number == number, first: 1, second: 1);
        // The variable was read when the rule was declared.
        number = 2;
        await AssertFound((_, s) => s.Key.Number == number, first: 2, second: 2);
        await AssertFound(static (_, s) => s.Type == DocType.Other, first: 2, second: 2);
        await AssertFound((_, s) => s.Type == type, first: 1, second: 1);
        await AssertFound(static (_, s) => s.Unsigned == UnsignedCode.Greatest, first: 1, second: 1);
        await AssertFound(static (_, s) => s.Long == LongCode.Greatest, first: 1, second: 1);
        await AssertFound(static (_, s) => s.Big == long.MaxValue, first: 1, second: 1);
        await AssertFound(static (_, s) => s.Flag == true, first: 1, second: 1);
        await AssertFound(static (_, s) => s.Token == Guid.Empty, first: 2, second: 2);
        await AssertFound(static (_, s) => s.At == First.At, first: 1, second: 1);
        await AssertFound(static (_, s) => s.Digest == First.Digest, first: 1, second: 1);
        await AssertFound(static (_, s) => s.Print == Second.Print, first: 2, second: 2);
        await AssertFound(static (_, s) => s.File.Hash == Second.File.Hash, first: 2, second: 2);
        await AssertFound(static (_, s) => s.Note == "first", first: 1, second: 1);
        await AssertFound(static (_, s) => s.Note == "none", first: null, second: null);
    }

    /// <summary>Checks what the jobs of both samples find, or that they wait.</summary>
    private static async Task AssertFound(
        Expression<Func<SampleInputs, Sample, bool>> condition,
        int? first,
        int? second)
    {
        await using var database = await RuleDatabase<Rule<SampleInputs, SampleResult>>.Create(
            facts => NewRule(facts, condition));
        await database.Record(First, Second);
        await database.RunOnce(database.Declarations.RunWith(
            static (chunk, _) =>
            {
                foreach (var job in chunk.Jobs)
                {
                    job.Complete(new SampleResult(job.Inputs.Anchor.Id, job.Inputs.Found.Id));
                }
                return Task.CompletedTask;
            },
            chunkSize: 10));
        var results = await database.ReadCurrent<SampleResult>();
        var found = results.ToDictionary(keySelector: static r => r.Id, elementSelector: static r => (int?) r.Found);
        Assert.Equal(expected: first, actual: found.GetValueOrDefault(First.Id));
        Assert.Equal(expected: second, actual: found.GetValueOrDefault(Second.Id));
        Assert.All(database.ReadAttempts(), static attempt => Assert.Equal(SavedEnding.Accepted, attempt.Ending));
    }

    private static RuleBuilder<SampleInputs, SampleResult> NewRule(
        FactsBuilder facts,
        Expression<Func<SampleInputs, Sample, bool>> condition)
    {
        facts.Kind<Sample>();
        facts.Kind<SampleResult>();
        var rule = facts.Rule<SampleInputs>()
            .Producing<SampleResult>()
            .Create("find", version: 1);
        rule.Anchor(i => i.Anchor);
        rule.Lookup(i => i.Found)
            .Where(condition);
        return rule;
    }

    [Fact]
    public void OtherConditionsAreErrors()
    {
        string? nothing = null;
        AssertRefused(static (i, s) => s.Id == i.Anchor.Id || s.Flag == true, "not a comparison with `==`");
        AssertRefused(static (_, s) => s.Id > 1, "not a comparison with `==`");
        AssertRefused(static (_, s) => s.Flag, "not a comparison with `==`");
        AssertRefused(static (_, s) => !s.Flag, "not a comparison with `==`");
        AssertRefused(static (_, s) => s.Note == null, "is null");
        AssertRefused((_, s) => s.Note == nothing, "is null");
        AssertRefused(static (_, s) => s.Key.Number == s.Id, "both use the fact to find");
        AssertRefused(static (i, _) => i.Anchor.Id == 1, "do not use the fact to find");
        AssertRefused(static (i, s) => s.Id == i.Found.Id, "must be declared before");
        AssertRefused(static (_, s) => s.Id + 1 == 2, "is not a property");
        AssertRefused(static (i, s) => s.Id == i.Anchor.Id + 1, "is not a property");
        AssertRefused(static (_, s) => s.Note!.ToLowerInvariant() == "x", "is not a property");
        AssertRefused(static (_, s) => s.File == First.File, "Files are compared by their hash");
        AssertRefused(static (i, s) => s.File == i.Anchor.File, "Files are compared by their hash");
        AssertRefused(static (i, s) => s.Big == i.Anchor.Id, "has the type Int64, but");
    }

    private static void AssertRefused(Expression<Func<SampleInputs, Sample, bool>> condition, string reason)
    {
        var facts = new FactsBuilder();
        var error = Assert.Throws<ArgumentException>(() => NewRule(facts, condition));
        Assert.Contains(expectedSubstring: reason, actualString: error.Message);
        Assert.Contains("cannot be a condition of input 'Found' of rule 'find'", error.Message, StringComparison.Ordinal);
    }

    [Fact]
    public async Task AConditionUsesAPropertyThatTheClassDoesNotHave()
    {
        await using var database = await RuleDatabase<ExtraProperty>.Create(static facts => new ExtraProperty(facts));
        var tag = database.Declarations.Tag;
        using (var changes = database.Partition.NewChangeSet())
        {
            foreach (var sample in new[] { First, Second })
            {
                var fact = database.Declarations.Sample.NewFact(sample);
                fact.Set(tag, $"tag {sample.Id}");
                changes.Record(fact);
            }
            await changes.Save(Ct);
        }
        await using var run = await database.Partition.StartRun(Ct);
        await using var frontier = await run.Frontier(database.Declarations.Rule, Ct);
        await using var chunk = await frontier.Claim(maxJobs: 2, Ct);
        Assert.NotNull(chunk);
        Assert.Equal(expected: 2, actual: chunk.Jobs.Count);
        foreach (var job in chunk.Jobs)
        {
            var id = job.Inputs.Anchor.Id;
            Assert.Equal(expected: id, actual: job.Inputs.Found.Id);
        }
    }

    private sealed class ExtraProperty
    {
        internal ExtraProperty(FactsBuilder facts)
        {
            var sample = facts.Kind<Sample>();
            var tag = sample.AddProperty<string>("Tag");
            facts.Kind<SampleResult>();
            var rule = facts.Rule<SampleInputs>()
                .Producing<SampleResult>()
                .Create("find", version: 1);
            rule.Anchor(i => i.Anchor);
            rule.Lookup(i => i.Found)
                .Where((i, s) => Facts.GetValue(s, tag) == Facts.GetValue(i.Anchor, tag));
            Sample = sample;
            Tag = tag;
            Rule = rule;
        }

        internal FactKind<Sample> Sample { get; }
        internal PropertyId<Sample, string> Tag { get; }
        internal Rule<SampleInputs, SampleResult> Rule { get; }
    }
}
