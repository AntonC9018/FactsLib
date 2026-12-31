namespace FactsLib.Tests;

/// <summary>A partition with three facts, to compare what filters find with what C# accepts.</summary>
internal sealed record SampleDatabase(FactsEngine Engine, Partition Partition, FactKind<Sample> Samples) : IAsyncDisposable
{
    internal static readonly Sample First = NewSample(id: 1, "first") with
    {
        Type = DocType.Title,
        Flag = true,
        Note = "first",
        Spare = new SampleKey("spare", Number: 7),
        Unsigned = UnsignedCode.Greatest,
        Long = LongCode.Greatest,
    };

    internal static readonly Sample Second = NewSample(id: 2, "second") with
    {
        Big = 5,
    };

    internal static readonly Sample Third = NewSample(id: 3, "first") with
    {
        Note = "third",
    };

    internal static async Task<SampleDatabase> Open(TempFolder temp, CancellationToken ct)
    {
        var facts = new FactsBuilder();
        facts.InputFolder(SampleFile.Folder.Name);
        var years = facts.PartitionKey<Year>();
        FactKind<Sample> samples = facts.Kind<Sample>();
        var path = temp.PathOf("filters.db");
        var engine = await facts.Open($"Data Source={path}", TestHandlers.Migrate, ct);
        var options = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        var partition = await engine.OpenPartition(years, new Year(2026), options, ct);
        using (var changes = partition.NewChangeSet())
        {
            changes.RecordRange([First, Second, Third]);
            await changes.Save(ct);
        }
        return new SampleDatabase(engine, partition, samples);
    }

    internal async Task AssertFinds<TValues>(
        Filter<Sample, TValues> filter,
        Func<Sample, bool> accepts,
        int count,
        CancellationToken ct)
    {
        await using var found = Partition.QueryCurrent(filter, ct);
        var ids = new List<int>();
        await foreach (var sample in found)
        {
            ids.Add(sample.GetValue().Id);
        }
        var expected = new[] { First, Second, Third }
            .Where(accepts)
            .Select(static sample => sample.Id);
        Assert.Equal(expected: count, actual: ids.Count);
        Assert.Equal(expected: expected, actual: ids.Order());
    }

    public async ValueTask DisposeAsync()
    {
        await Partition.DisposeAsync();
        await Engine.DisposeAsync();
    }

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
}
