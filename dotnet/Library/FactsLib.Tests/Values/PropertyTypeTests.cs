namespace FactsLib.Tests;

[FactKind]
public sealed record AllTypesFact(
    [FactKey] string Key,
    int IntValue,
    long LongValue,
    bool BoolValue,
    DocType EnumValue,
    DateTimeOffset Timestamp,
    DateOnly Date,
    Guid Id,
    string ShortText,
    string LongText,
    byte[] ShortBytes,
    byte[] LongBytes,
    FileContent File,
    Hash<string> TextHash,
    Hash<byte[]> BytesHash,
    Fingerprint<string> TextPrint,
    Fingerprint<byte[]> BytesPrint,
    string? OptionalText,
    int? OptionalInt);

public sealed class PropertyTypeTests
{
    [Fact]
    public async Task AllPropertyTypes_RoundTripCorrectly()
    {
        CancellationToken ct = TestContext.Current.CancellationToken;
        using var temp = new TempFolder();
        string inputDir = temp.CreateSubfolder("files");
        temp.WriteFile(directory: inputDir, name: "sample.bin", "payload-for-all-types"u8);
        string dbPath = temp.PathOf("all-types.db");

        var facts = new FactsBuilder();
        InputFolder folder = facts.InputFolder("files");
        PartitionKey<Year> years = facts.PartitionKey<Year>();
        facts.Kind<AllTypesFact>();

        await using FactsEngine engine = await facts.Open($"Data Source={dbPath}", ct);
        await engine.Migrate(ct);

        var options = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        options.InputFolders[folder] = inputDir;
        await using Partition part = await engine.OpenPartition(years, new Year(2026), options, ct);
        FileContent file = await part.InputFile(folder, "sample.bin", ct);

        string longText = new('L', 64);
        byte[] shortBytes = [1, 2, 3];
        byte[] longBytes = Enumerable.Range(start: 0, count: 80)
            .Select(static i => (byte) i)
            .ToArray();
        var timestamp = new DateTimeOffset(year: 2026, month: 12, day: 20, hour: 14, minute: 30, second: 0, TimeSpan.Zero);
        var date = new DateOnly(year: 2026, month: 12, day: 20);
        var id = Guid.NewGuid();
        Hash<string> textHash = Hash.Of(longText);
        Hash<byte[]> bytesHash = Hash.Of(longBytes);
        Fingerprint<string> textPrint = Fingerprint.Of(longText);
        Fingerprint<byte[]> bytesPrint = Fingerprint.Of(shortBytes);

        var withEmptyString = new AllTypesFact(
            Key: "empty",
            IntValue: 42,
            LongValue: 9_876_543_210L,
            BoolValue: true,
            EnumValue: DocType.Title,
            Timestamp: timestamp,
            Date: date,
            Id: id,
            ShortText: "hi",
            LongText: longText,
            ShortBytes: shortBytes,
            LongBytes: longBytes,
            File: file,
            TextHash: textHash,
            BytesHash: bytesHash,
            TextPrint: textPrint,
            BytesPrint: bytesPrint,
            OptionalText: string.Empty,
            OptionalInt: 7);

        var withMissingOptionals = withEmptyString with
        {
            Key = "missing",
            BoolValue = false,
            EnumValue = DocType.Other,
            OptionalText = null,
            OptionalInt = null,
        };

        using (ChangeSet changes = part.NewChangeSet())
        {
            changes.RecordRange([withEmptyString, withMissingOptionals]);
            ChangeCounts counts = await changes.Save(ct);
            Assert.Equal(expected: 2, actual: counts.Added);
        }

        var results = new Dictionary<string, AllTypesFact>(StringComparer.Ordinal);
        await using var found = part.QueryAllCurrent<AllTypesFact>(ct);
        await foreach (Accessor<AllTypesFact> row in found)
        {
            AllTypesFact copy = row.GetValue();
            results[copy.Key] = copy;
        }

        Assert.Equal(expected: 2, actual: results.Count);

        AllTypesFact a = results["empty"];
        Assert.Equal(expected: 42, actual: a.IntValue);
        Assert.Equal(expected: 9_876_543_210L, actual: a.LongValue);
        Assert.True(a.BoolValue);
        Assert.Equal(expected: DocType.Title, actual: a.EnumValue);
        Assert.Equal(expected: timestamp, actual: a.Timestamp);
        Assert.Equal(expected: date, actual: a.Date);
        Assert.Equal(expected: id, actual: a.Id);
        Assert.Equal(expected: "hi", actual: a.ShortText);
        Assert.Equal(expected: longText, actual: a.LongText);
        Assert.Equal(expected: shortBytes, actual: a.ShortBytes);
        Assert.Equal(expected: longBytes, actual: a.LongBytes);
        Assert.Equal(expected: file, actual: a.File);
        Assert.Equal(expected: textHash, actual: a.TextHash);
        Assert.Equal(expected: bytesHash, actual: a.BytesHash);
        Assert.Equal(expected: textPrint, actual: a.TextPrint);
        Assert.Equal(expected: bytesPrint, actual: a.BytesPrint);
        Assert.NotNull(a.OptionalText);
        Assert.Equal(expected: string.Empty, actual: a.OptionalText);
        Assert.Equal(expected: 7, actual: a.OptionalInt);

        AllTypesFact b = results["missing"];
        Assert.False(b.BoolValue);
        Assert.Equal(expected: DocType.Other, actual: b.EnumValue);
        Assert.Null(b.OptionalText);
        Assert.Null(b.OptionalInt);
    }
}
