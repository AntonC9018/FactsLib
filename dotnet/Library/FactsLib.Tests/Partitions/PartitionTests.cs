namespace FactsLib.Tests;

public sealed class PartitionTests
{
    [Fact]
    public async Task Partitions_ModesIsolationAndInputFolders()
    {
        CancellationToken ct = TestContext.Current.CancellationToken;
        using var temp = new TempFolder();
        string dir2025 = temp.CreateSubfolder("y2025");
        string dir2026 = temp.CreateSubfolder("y2026");
        temp.WriteFile(directory: dir2025, name: "doc.pdf", "from-2025"u8);
        temp.WriteFile(directory: dir2026, name: "doc.pdf", "from-2026"u8);
        string dbPath = temp.PathOf("partitions.db");

        var facts = new FactsBuilder();
        InputFolder docs = facts.InputFolder("docs");
        PartitionKey<Year> years = facts.PartitionKey<Year>();
        facts.Kind<Pdf>();

        await using FactsEngine engine = await facts.Open($"Data Source={dbPath}", ct);
        await engine.Migrate(ct);

        var openOnly = new PartitionOptions
        {
            Mode = PartitionMode.Open,
        };
        await Assert.ThrowsAsync<PartitionNotFoundException>(() =>
            engine.OpenPartition(years, new Year(2026), openOnly, ct));

        var create2026 = new PartitionOptions
        {
            Mode = PartitionMode.Create,
        };
        create2026.InputFolders[docs] = dir2026;
        await using (Partition p2026 = await engine.OpenPartition(years, new Year(2026), create2026, ct))
        {
            FileContent f = await p2026.InputFile(docs, "doc.pdf", ct);
            Hash<byte[]> expected2026 = Hash.Of("from-2026"u8);
            Assert.Equal(expected: expected2026, actual: f.Hash);
            using ChangeSet cs = p2026.NewChangeSet();
            cs.Record(new Pdf("doc.pdf", f));
            await cs.Save(ct);
        }

        var duplicateCreate = new PartitionOptions
        {
            Mode = PartitionMode.Create,
        };
        await Assert.ThrowsAsync<PartitionExistsException>(() =>
            engine.OpenPartition(years, new Year(2026), duplicateCreate, ct));

        var openOrCreate2025 = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        openOrCreate2025.InputFolders[docs] = dir2025;
        await using (Partition p2025 = await engine.OpenPartition(years, new Year(2025), openOrCreate2025, ct))
        {
            FileContent f = await p2025.InputFile(docs, "doc.pdf", ct);
            Assert.Equal(expected: Hash.Of("from-2025"u8), actual: f.Hash);
            using ChangeSet cs = p2025.NewChangeSet();
            cs.Record(new Pdf("doc.pdf", f));
            await cs.Save(ct);
        }

        await using (Partition p2026 = await engine.OpenPartition(years, new Year(2026), openOnly, ct))
        {
            var items = new List<Pdf>();
            await using var pdfs = p2026.QueryAllCurrent<Pdf>(ct);
            await foreach (Accessor<Pdf> row in pdfs)
            {
                items.Add(row.GetValue());
            }
            Hash<byte[]> actual2026 = Assert.Single(items).File.Hash;
            Assert.Equal(expected: Hash.Of("from-2026"u8), actual: actual2026);
        }

        await using (Partition p2025 = await engine.OpenPartition(years, new Year(2025), openOnly, ct))
        {
            var items = new List<Pdf>();
            await using var found = p2025.QueryAllCurrent<Pdf>(ct);
            await foreach (Accessor<Pdf> row in found)
            {
                items.Add(row.GetValue());
            }
            Hash<byte[]> actual2025 = Assert.Single(items).File.Hash;
            Assert.Equal(expected: Hash.Of("from-2025"u8), actual: actual2025);
        }
    }
}
