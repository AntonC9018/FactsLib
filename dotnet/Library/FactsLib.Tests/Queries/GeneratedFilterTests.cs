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
    private static readonly Sample First = NewSample(id: 1, "first") with
    {
        Type = DocType.Title,
        Flag = true,
        Note = "first",
        Spare = new SampleKey("spare", Number: 7),
        Unsigned = UnsignedCode.Greatest,
        Long = LongCode.Greatest,
    };

    private static readonly Sample Second = NewSample(id: 2, "second") with
    {
        Big = 5,
    };

    private static readonly Sample Third = NewSample(id: 3, "first") with
    {
        Note = "third",
    };

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    private static Sample NewSample(int id, string text)
    {
        var bytes = System.Text.Encoding.UTF8.GetBytes(text);
        var hash = Hash.Of(bytes);
        var file = SampleFile.New(SampleFile.Folder, $"{text}.pdf", bytes.Length, DateTimeOffset.UnixEpoch, hash);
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
            DateTimeOffset.UnixEpoch.AddDays(id),
            digest,
            print,
            file,
            Note: null);
    }

    [Fact]
    public async Task AGeneratedFilterFindsTheFactsThatTheMethodAccepts()
    {
        using var temp = new TempFolder();
        await using var database = await Open(temp);
        var partition = database.Partition;

        await AssertSame(SampleFilters.InGroup("first"), static s => SampleFilters.InGroup(s, "first"), count: 2);
        await AssertSame(SampleFilters.InGroup("other"), static s => SampleFilters.InGroup(s, "other"), count: 0);
        await AssertSame(SampleFilters.HasKey(Third.Key), static s => SampleFilters.HasKey(s, Third.Key), count: 1);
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
            SampleFilters.HasValues(flag: true, First.Token, First.At),
            static s => SampleFilters.HasValues(s, flag: true, First.Token, First.At),
            count: 1);
        await AssertSame(
            SampleFilters.HasHashes(First.Digest, First.Print),
            static s => SampleFilters.HasHashes(s, First.Digest, First.Print),
            count: 2);
        await AssertSame(SampleFilters.HasFile(First.File), static s => SampleFilters.HasFile(s, First.File), count: 2);

        async Task AssertSame<TValues>(Filter<Sample, TValues> filter, Func<Sample, bool> accepts, int count)
        {
            await using var found = partition.QueryCurrent(filter, Ct);
            var ids = new List<int>();
            await foreach (var sample in found)
            {
                ids.Add(sample.GetValue().Id);
            }
            var expected = new[] { First, Second, Third }
                .Where(accepts)
                .Select(static sample => sample.Id);
            Assert.Equal(count, ids.Count);
            Assert.Equal(expected, ids.Order());
        }
    }

    [Fact]
    public async Task AFilterThatWasNotGeneratedIsRefused()
    {
        using var temp = new TempFolder();
        await using var database = await Open(temp);
        var partition = database.Partition;

        Assert.Throws<ArgumentException>(paramName: "filter", () => partition.QueryCurrent(default(Filter<Sample, string>), Ct));
    }

    private static async Task<TestDatabase> Open(TempFolder temp)
    {
        var facts = new FactsBuilder();
        facts.InputFolder(SampleFile.Folder.Name);
        var years = facts.PartitionKey<Year>();
        facts.Kind<Sample>();
        var path = temp.PathOf("filters.db");
        var engine = await facts.Open($"Data Source={path}", TestHandlers.Migrate, Ct);
        var options = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        var partition = await engine.OpenPartition(years, new Year(2026), options, Ct);
        using (var changes = partition.NewChangeSet())
        {
            changes.RecordRange([First, Second, Third]);
            await changes.Save(Ct);
        }
        return new TestDatabase(engine, partition);
    }

    private sealed record TestDatabase(FactsEngine Engine, Partition Partition) : IAsyncDisposable
    {
        public async ValueTask DisposeAsync()
        {
            await Partition.DisposeAsync();
            await Engine.DisposeAsync();
        }
    }
}
