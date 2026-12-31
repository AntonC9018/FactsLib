namespace FactsLib.Tests;

public static partial class SampleFilters
{
    private const string FirstNote = "first";

    public static int Lowest => 1;

    [Filter]
    public static bool InGroup(Sample sample, string group) => sample.Key.Group == group;

    [Filter]
    public static bool HasKey(Sample sample, SampleKey key) =>
        sample.Key.Group == key.Group && key.Number == sample.Key.Number;

    [Filter]
    public static bool NotInGroup(Sample sample, string group)
    {
        return !(sample.Key.Group == group || sample.Id == 3);
    }

    [Filter]
    public static bool HasNote(Sample sample, string? note) => sample.Note == note;

    [Filter]
    public static bool HasAnyNote(Sample sample) => sample.Note != null;

    [Filter]
    public static bool HasFirstNote(Sample sample) => sample.Note == FirstNote;

    [Filter]
    public static bool IsLowest(Sample sample) => sample.Id == Lowest;

    [Filter]
    public static bool HasNoSpare(Sample sample) => sample.Spare == null;

    [Filter]
    public static bool HasType(Sample sample, DocType type = DocType.Title) => sample.Type == type;

    [Filter]
    public static bool IsTitle(Sample sample) => sample.Type == DocType.Title;

    [Filter]
    public static bool HasBig(Sample sample, int big) => sample.Big == big;

    [Filter]
    public static bool HasCodes(Sample sample, UnsignedCode unsigned, LongCode @long) =>
        sample.Unsigned == unsigned && sample.Long == @long;

    [Filter]
    public static bool HasValues(Sample sample, bool flag, Guid token, DateTimeOffset at) =>
        sample.Flag == flag && sample.Token == token && sample.At == at;

    [Filter]
    public static bool HasHashes(Sample sample, Hash<string> digest, Fingerprint<string> print) =>
        sample.Digest == digest && sample.Print == print;

    [Filter]
    public static bool HasFile(Sample sample, FactFile file) => sample.File.Hash == file.Hash;
}

public sealed class GeneratedFilterTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Fact]
    public async Task AGeneratedFilterFindsTheFactsThatTheMethodAccepts()
    {
        using var temp = new TempFolder();
        await using var database = await SampleDatabase.Open(temp, Ct);

        await AssertSame(SampleFilters.InGroup("first"), static s => SampleFilters.InGroup(s, "first"), count: 2);
        await AssertSame(SampleFilters.InGroup("other"), static s => SampleFilters.InGroup(s, "other"), count: 0);
        await AssertSame(SampleFilters.HasKey(SampleDatabase.Third.Key), static s => SampleFilters.HasKey(s, SampleDatabase.Third.Key), count: 1);
        await AssertSame(SampleFilters.NotInGroup("first"), static s => SampleFilters.NotInGroup(s, "first"), count: 1);
        await AssertSame(SampleFilters.HasNote("third"), static s => SampleFilters.HasNote(s, "third"), count: 1);
        await AssertSame(SampleFilters.HasNote(note: null), static s => SampleFilters.HasNote(s, note: null), count: 1);
        await AssertSame(SampleFilters.HasAnyNote(), SampleFilters.HasAnyNote, count: 2);
        await AssertSame(SampleFilters.HasFirstNote(), SampleFilters.HasFirstNote, count: 1);
        await AssertSame(SampleFilters.IsLowest(), SampleFilters.IsLowest, count: 1);
        await AssertSame(SampleFilters.HasNoSpare(), SampleFilters.HasNoSpare, count: 2);
        await AssertSame(SampleFilters.HasType(), static s => SampleFilters.HasType(s), count: 1);
        await AssertSame(SampleFilters.HasType(DocType.Other), static s => SampleFilters.HasType(s, DocType.Other), count: 2);
        await AssertSame(SampleFilters.IsTitle(), SampleFilters.IsTitle, count: 1);
        await AssertSame(SampleFilters.HasBig(5), static s => SampleFilters.HasBig(s, 5), count: 1);
        await AssertSame(
            SampleFilters.HasCodes(UnsignedCode.Greatest, LongCode.Greatest),
            static s => SampleFilters.HasCodes(s, UnsignedCode.Greatest, LongCode.Greatest),
            count: 1);
        await AssertSame(
            SampleFilters.HasValues(flag: true, SampleDatabase.First.Token, SampleDatabase.First.At),
            static s => SampleFilters.HasValues(s, flag: true, SampleDatabase.First.Token, SampleDatabase.First.At),
            count: 1);
        await AssertSame(
            SampleFilters.HasHashes(SampleDatabase.First.Digest, SampleDatabase.First.Print),
            static s => SampleFilters.HasHashes(s, SampleDatabase.First.Digest, SampleDatabase.First.Print),
            count: 2);
        await AssertSame(SampleFilters.HasFile(SampleDatabase.First.File), static s => SampleFilters.HasFile(s, SampleDatabase.First.File), count: 2);

        Task AssertSame<TValues>(Filter<Sample, TValues> filter, Func<Sample, bool> accepts, int count) =>
            database.AssertFinds(filter, accepts, count, Ct);
    }

    [Fact]
    public async Task AFilterThatWasNotGeneratedIsRefused()
    {
        using var temp = new TempFolder();
        await using var database = await SampleDatabase.Open(temp, Ct);
        var partition = database.Partition;

        Assert.Throws<ArgumentException>(paramName: "filter", () => partition.QueryCurrent(default(Filter<Sample, string>), Ct));
    }
}
