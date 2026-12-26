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
    LongCode Long = LongCode.None,
    SampleWrapper Wrapped = default,
    int Version = 1,
    SampleKey? Spare = null,
    SampleScan? Scan = null,
    byte[]? Photo = null,
    ByteCode Small = ByteCode.None,
    SamplePart? Part = null,
    SampleArea? Area = null,
    SampleRange? Range = null);

/// <summary>It has no <c>==</c>, so C# compares it by reference.</summary>
public sealed class SamplePart
{
    public required string Name { get; init; }
}

public readonly record struct SampleArea(int Start, int End);

/// <summary>Can be compared with another type that has the same properties and more.</summary>
public readonly record struct SampleRange(int Start, int End, int Step)
{
    public static bool operator ==(SampleArea area, SampleRange range) => area.Start == range.Start;

    public static bool operator !=(SampleArea area, SampleRange range) => !(area == range);
}

public enum ByteCode : byte
{
    None = 0,
    Greatest = byte.MaxValue,
}

public enum WideCode : long
{
    None = 0,
    First = 1,
}

public readonly record struct SampleWrapper(int Id);

public readonly record struct SampleScan(int Number, FileContent File);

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
        Spare = new SampleKey("spare", Number: 7),
        Photo = [],
        Unsigned = UnsignedCode.Greatest,
        Long = LongCode.Greatest,
        Small = ByteCode.Greatest,
        Part = new SamplePart
        {
            Name = "part",
        },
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
        // The second has no note, so it finds the one without a note, which is itself.
        await AssertFound(static (i, s) => s.Note == i.Anchor.Note, first: 1, second: 2);
    }

    [Fact]
    public async Task AConditionFindsTheFactsThatDiffer()
    {
        // There are two samples, so each finds the other.
        await AssertFound(static (inputs, sample) => sample.Big != inputs.Anchor.Big, first: 2, second: 1);
        await AssertFound(static (inputs, sample) => inputs.Anchor.Type != sample.Type, first: 2, second: 1);
        await AssertFound(
            static (inputs, sample) => sample.File.Hash != inputs.Anchor.File.Hash,
            first: 2,
            second: 1);
        await AssertFound(static (_, sample) => sample.Type != DocType.Other, first: 1, second: 1);
        // Null differs from any value.
        await AssertFound(static (inputs, sample) => sample.Note != inputs.Anchor.Note, first: 2, second: 1);
        await AssertFound(static (_, sample) => sample.Note != "first", first: 2, second: 2);
        await AssertFound(static (_, sample) => sample.Note != "second" && sample.Id != 2, first: 1, second: 1);
    }

    [Fact]
    public async Task AConditionComparesWithNull()
    {
        // The value of a variable counts, also if it is null.
        string? nothing = null;
        await AssertFound(static (_, sample) => sample.Note == null, first: 2, second: 2);
        await AssertFound((_, sample) => sample.Note == nothing, first: 2, second: 2);
        await AssertFound(static (_, sample) => null != sample.Note, first: 1, second: 1);
        // If an earlier fact does not meet a condition, nothing is found for it.
        await AssertFound(
            static (inputs, sample) => sample.Id == inputs.Anchor.Id && inputs.Anchor.Note != null,
            first: 1,
            second: null);
        await AssertFound(
            static (inputs, sample) => sample.Id == inputs.Anchor.Id && inputs.Anchor.Note == null,
            first: null,
            second: 2);
        await AssertFound(
            static (inputs, sample) => sample.Note == inputs.Anchor.Note && sample.Note != null,
            first: 1,
            second: null);
        await AssertFound(static (_, sample) => sample.Photo == null, first: 2, second: 2);
        await AssertFound(
            static (inputs, sample) => sample.Id == inputs.Anchor.Id && inputs.Anchor.Photo != null,
            first: 1,
            second: null);
        // An object is null if it has none of its properties.
        await AssertFound(static (_, sample) => sample.Spare == null, first: 2, second: 2);
        await AssertFound(static (_, sample) => sample.Spare != null, first: 1, second: 1);
        await AssertFound(static (inputs, sample) => sample.Spare == inputs.Anchor.Spare, first: 1, second: 2);
        await AssertFound(static (_, sample) => sample.Spare == default, first: 2, second: 2);
        await AssertFound(static (_, sample) => sample.Part == null, first: 2, second: 2);
        // A conversion to an object does not change what is null.
        await AssertFound(static (_, sample) => (object?) sample.Spare == null, first: 2, second: 2);
        await AssertFound(static (_, sample) => (object?) sample.Note != null, first: 1, second: 1);
        await AssertFound(
            static (inputs, sample) => sample.Id == inputs.Anchor.Id && (object?) inputs.Anchor.Photo != null,
            first: 1,
            second: null);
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
        await AssertFound(static (_, s) => (DocType) s.Id == (DocType) 1, first: 1, second: 1);
        // Some of these integers have types that no property can have.
        await AssertFound(static (_, s) => (ulong) s.Unsigned == uint.MaxValue, first: 1, second: 1);
        await AssertFound(static (_, s) => (ulong) s.Unsigned == ulong.MaxValue, first: null, second: null);
        await AssertFound(static (_, s) => (ulong) s.Long == ulong.MaxValue, first: 1, second: 1);
        await AssertFound(static (_, s) => (uint) s.Small == 255U, first: 1, second: 1);
        await AssertFound(static (_, s) => (short) s.Small == (short) 255, first: 1, second: 1);
        await AssertFound(static (_, s) => (ushort) s.Small != (ushort) 255, first: 2, second: 2);
        await AssertFound(static (_, s) => (WideCode) s.Id == WideCode.First, first: 1, second: 1);
    }

    /// <summary>Checks what the jobs of both samples find, or that they wait.</summary>
    private static async Task AssertFound(
        Expression<Func<SampleInputs, Sample, bool>> condition,
        int? first,
        int? second)
    {
        await using var database = await RuleDatabase<Rule<SampleInputs, SampleResult>>.Create(
            facts => NewRule(facts, condition));
        // Only the first call of Where leaves these out.
        var oldFirst = First with
        {
            Id = 3,
            Version = 0,
        };
        var oldSecond = Second with
        {
            Id = 4,
            Version = 0,
        };
        await database.Record(First, Second, oldFirst, oldSecond);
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
            .Where(static (_, s) => s.Version == 1)
            .Where(condition);
        return rule;
    }

    [Fact]
    public void APickNeedsOnePropertyThatSortsAsInCSharp()
    {
        AssertPickRefused(static (lookup, _) => lookup.PickMaxBy(s => s.Long), reason: "based on ulong");
        AssertPickRefused(static (lookup, _) => lookup.PickMaxBy(s => s.Wrapped), reason: "must name one property");
        AssertPickRefused(static (lookup, _) => lookup.PickMaxBy(s => s.Key), reason: "must name one property");
        AssertPickRefused(static (lookup, _) => lookup.PickMaxBy(s => s.At.Year), reason: "must name one property");
        AssertPickRefused(static (lookup, _) => lookup.PickMaxBy(s => s.File.Hash), reason: "must name one property");
        AssertPickRefused(
            static (lookup, copy) => lookup.PickMaxBy(s => Facts.GetValue(s, copy).Hash),
            reason: "must name one property");
    }

    /// <param name="pick">Adds a pick. It gets a file property that the class does not have.</param>
    /// <param name="reason">Part of the error.</param>
    private static void AssertPickRefused(
        Action<LookupBuilder<SampleInputs, Sample>, PropertyId<Sample, FileContent>> pick,
        string reason)
    {
        var facts = new FactsBuilder();
        PropertyId<Sample, FileContent> copy = facts.Kind<Sample>()
            .AddProperty<FileContent>("Copy");
        facts.Kind<SampleResult>();
        var rule = facts.Rule<SampleInputs>()
            .Producing<SampleResult>()
            .Create("find", version: 1);
        var lookup = rule.Lookup(i => i.Found);
        var error = Assert.Throws<ArgumentException>(() => pick(lookup, copy));
        Assert.Contains(expectedSubstring: reason, actualString: error.Message);
    }

    [Fact]
    public void OtherConditionsAreErrors()
    {
        AssertRefused(static (i, s) => s.Id == i.Anchor.Id || s.Flag == true, "not a comparison with `==` or `!=`");
        AssertRefused(static (_, s) => s.Id > 1, "not a comparison with `==` or `!=`");
        AssertRefused(static (_, s) => s.Flag, "not a comparison with `==` or `!=`");
        AssertRefused(static (_, s) => !s.Flag, "not a comparison with `==` or `!=`");
        AssertRefused(static (_, s) => s.Key != First.Key, "Compare each of its properties");
        AssertRefused(static (i, s) => s.Key != i.Anchor.Key, "cannot be compared with `!=`");
        AssertRefused(static (_, s) => s.Key.Group == null, "always has a value");
        AssertRefused(static (_, s) => s.Key.Number == s.Id, "both use the fact to find");
        AssertRefused(static (i, _) => i.Anchor.Id == 1, "does not use the fact to find");
        AssertRefused(static (i, s) => s.Id == i.Found.Id, "must be declared before");
        AssertRefused(static (_, s) => s.Id + 1 == 2, "is not a property");
        AssertRefused(static (i, s) => s.Id == i.Anchor.Id + 1, "is not a property");
        AssertRefused(static (_, s) => s.Note!.ToLowerInvariant() == "x", "is not a property");
        AssertRefused(static (_, s) => s.File == First.File, "Files are compared by their hash");
        AssertRefused(static (i, s) => s.File == i.Anchor.File, "Files are compared by their hash");
        AssertRefused(static (i, s) => s.Big == i.Anchor.Id, "has the type Int64, but");
        AssertRefused(static (i, s) => (int) s.Type == i.Anchor.Id, "has the type DocType, but");
        AssertRefused(static (i, s) => s.Scan == i.Anchor.Scan, "Files are compared by their hash");
        AssertRefused(static (_, s) => s.Wrapped == new SampleWrapper(1), "Compare each of its properties");
        AssertRefused(static (_, s) => (UnsignedCode) s.Type == UnsignedCode.Greatest, "is not a property");
        AssertRefused(static (i, s) => s.Part == i.Anchor.Part, "C# compares SamplePart by reference");
        AssertRefused(static (i, s) => s.Photo == i.Anchor.Photo, "C# compares arrays by reference");
        AssertRefused(static (_, s) => s.Photo == First.Photo, "C# compares arrays by reference");
        AssertRefused(
            static (i, s) => s.Area!.Value == i.Anchor.Range!.Value,
            "'Area' has the type SampleArea, but 'Range' has SampleRange");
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
        await AssertFoundByExtra(
            static ids => (i, s) => Facts.GetValue(s, ids.Tag) == Facts.GetValue(i.Anchor, ids.Tag),
            first: 1,
            second: 2);
        await AssertFoundByExtra(
            static ids => (_, s) => Facts.GetValue(s, ids.Tag) == "tag 2",
            first: 2,
            second: 2);
        // Only the first has a remark.
        await AssertFoundByExtra(
            static ids => (i, s) => Facts.GetValue(s, ids.Remark) == Facts.GetValue(i.Anchor, ids.Remark),
            first: 1,
            second: 2);
        await AssertFoundByExtra(
            static ids => (_, s) => Facts.GetValue(s, ids.Remark) == "remark",
            first: 1,
            second: 1);
        await AssertFoundByExtra(
            static ids => (_, sample) => Facts.GetValue(sample, ids.Remark) == null,
            first: 2,
            second: 2);
        await AssertFoundByExtra(
            static ids => (inputs, sample) => Facts.GetValue(inputs.Anchor, ids.Remark) != null
                && Facts.GetValue(sample, ids.Remark) != "remark",
            first: 2,
            second: null);
        await AssertFoundByExtra(
            static ids => (i, s) => Facts.GetValue(s, ids.Copy).Hash == Facts.GetValue(i.Anchor, ids.Copy).Hash,
            first: 1,
            second: 2);
        await AssertFoundByExtra(
            static ids => (_, s) => Facts.GetValue(s, ids.Size)!.Value == 1,
            first: 1,
            second: 1);
        await AssertFoundByExtra(
            static ids => (_, s) => (object?) Facts.GetValue(s, ids.Remark) == null,
            first: 2,
            second: 2);
        await AssertFoundByExtra(
            static ids => (_, s) => Facts.GetValue(s, ids.Copy).Hash == Second.File.Hash,
            first: 2,
            second: 2);
    }

    private static async Task AssertFoundByExtra(
        Func<ExtraProperty, Expression<Func<SampleInputs, Sample, bool>>> condition,
        int? first,
        int? second)
    {
        await using var database = await RuleDatabase<ExtraProperty>.Create(
            facts => new ExtraProperty(facts, condition));
        var tag = database.Declarations.Tag;
        using (var changes = database.Partition.NewChangeSet())
        {
            foreach (var sample in new[] { First, Second })
            {
                var fact = database.Declarations.Sample.NewFact(sample);
                fact.Set(tag, $"tag {sample.Id}");
                fact.Set(database.Declarations.Copy, sample.File);
                if (sample == First)
                {
                    fact.Set(database.Declarations.Remark, "remark");
                    fact.Set(database.Declarations.Size, 1);
                }
                changes.Record(fact);
            }
            await changes.Save(Ct);
        }
        await using var run = await database.Partition.StartRun(Ct);
        await using var frontier = await run.Frontier(database.Declarations.Rule, Ct);
        await using var chunk = await frontier.Claim(maxJobs: 2, Ct);
        Assert.NotNull(chunk);
        var found = chunk.Jobs.ToDictionary(
            keySelector: static job => (int) job.Inputs.Anchor.Id,
            elementSelector: static job => (int?) job.Inputs.Found.Id);
        Assert.Equal(expected: first, actual: found.GetValueOrDefault(First.Id));
        Assert.Equal(expected: second, actual: found.GetValueOrDefault(Second.Id));
    }

    private sealed class ExtraProperty
    {
        internal ExtraProperty(
            FactsBuilder facts,
            Func<ExtraProperty, Expression<Func<SampleInputs, Sample, bool>>> condition)
        {
            var sample = facts.Kind<Sample>();
            Tag = sample.AddProperty<string>("Tag");
            Remark = sample.AddOptionalProperty<string>("Remark");
            Size = sample.AddOptionalProperty<int>("Size");
            Copy = sample.AddProperty<FileContent>("Copy");
            facts.Kind<SampleResult>();
            var rule = facts.Rule<SampleInputs>()
                .Producing<SampleResult>()
                .Create("find", version: 1);
            rule.Anchor(i => i.Anchor);
            rule.Lookup(i => i.Found)
                .Where(condition(this));
            Sample = sample;
            Rule = rule;
        }

        internal FactKind<Sample> Sample { get; }
        internal PropertyId<Sample, string> Tag { get; }
        internal OptionalPropertyId<Sample, string> Remark { get; }
        internal OptionalPropertyId<Sample, int> Size { get; }
        internal PropertyId<Sample, FileContent> Copy { get; }
        internal Rule<SampleInputs, SampleResult> Rule { get; }
    }
}
