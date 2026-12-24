namespace FactsLib.Tests;

public sealed class HashingTests
{
    [Fact]
    public async Task HashingAndFingerprinting_AllOverloadsAndBoundarySizes()
    {
        CancellationToken ct = TestContext.Current.CancellationToken;

        int[] sizes = [0, 31, 32, 70_000];
        foreach (int size in sizes)
        {
            byte[] data = new byte[size];
            for (int i = 0; i < size; i++)
            {
                data[i] = (byte) ((i * 31) & 0xFF);
            }

            Hash<byte[]> fromArray = Hash.Of(data);
            Hash<byte[]> fromSpan = Hash.Of(data.AsSpan());
            await using var stream = new MemoryStream(data);
            Hash<byte[]> fromStream = await Hash.Of(stream, ct);
            Assert.Equal(expected: fromArray, actual: fromSpan);
            Assert.Equal(expected: fromArray, actual: fromStream);

            Fingerprint<byte[]> fpArray = Fingerprint.Of(data);
            Fingerprint<byte[]> fpSpan = Fingerprint.Of(data.AsSpan());
            await using var fpStreamInput = new MemoryStream(data);
            Fingerprint<byte[]> fpStream = await Fingerprint.Of(fpStreamInput, ct);
            Assert.Equal(expected: fpArray, actual: fpSpan);
            Assert.Equal(expected: fpArray, actual: fpStream);

            if (size < 32)
            {
                Assert.Equal(expected: Convert.ToHexStringLower(data), actual: fpArray.ToString());
            }
            else
            {
                Assert.Equal(expected: fromArray.ToString(), actual: fpArray.ToString());
            }
        }

        // String and Accessor<string> / Accessor<byte[]> overloads.
        using var temp = new TempFolder();
        var facts = new FactsBuilder();
        PartitionKey<Year> years = facts.PartitionKey<Year>();
        facts.Kind<BulkItem>();
        string hashDb = temp.PathOf("hash.db");
        await using FactsEngine engine = await facts.Open($"Data Source={hashDb}", ct);
        await engine.Migrate(ct);
        var openOpts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        await using Partition part = await engine.OpenPartition(years, new Year(2026), openOpts, ct);

        const string sampleText = "hello world";
        byte[] sampleBytes = [10, 20, 30];
        using (ChangeSet cs = part.NewChangeSet())
        {
            cs.Record(new BulkItem(Id: 1, Text: sampleText, Payload: sampleBytes));
            await cs.Save(ct);
        }

        Hash<string> expectedTextHash = Hash.Of(sampleText);
        Hash<byte[]> expectedBytesHash = Hash.Of(sampleBytes);
        Fingerprint<string> expectedTextPrint = Fingerprint.Of(sampleText);
        Fingerprint<byte[]> expectedBytesPrint = Fingerprint.Of(sampleBytes);

        await using var items = part.QueryAllCurrent<BulkItem>(ct);
        await foreach (Accessor<BulkItem> row in items)
        {
            Assert.Equal(expected: expectedTextHash, actual: Hash.Of(row.Text));
            Assert.Equal(expected: expectedBytesHash, actual: Hash.Of(row.Payload));
            Assert.Equal(expected: expectedTextPrint, actual: Fingerprint.Of(row.Text));
            Assert.Equal(expected: expectedBytesPrint, actual: Fingerprint.Of(row.Payload));
        }

        // Cancelled token on async Stream overloads.
        using var cts = new CancellationTokenSource();
        await cts.CancelAsync();
        await using var empty = new MemoryStream([1, 2, 3]);
        await Assert.ThrowsAsync<OperationCanceledException>(() => Hash.Of(empty, cts.Token));
        await Assert.ThrowsAsync<OperationCanceledException>(() => Fingerprint.Of(empty, cts.Token));
    }
}
