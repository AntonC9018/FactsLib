using Microsoft.Data.Sqlite;

namespace FactsLib.Tests;

public sealed class DamagedDataTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Fact]
    public async Task DamagedStoredRow_ThrowsDamagedDataException()
    {
        using var temp = new TempFolder();
        var dbPath = temp.PathOf("damaged-codecs.db");

        var facts = new FactsBuilder();
        var years = facts.PartitionKey<Year>();
        var kindBuilder = facts.AddKind("Typed");
        var id = kindBuilder.AddProperty<int>("Id", PropertyFlags.Key);
        var small = kindBuilder.AddProperty<int>("Small");
        FactKind kind = kindBuilder;

        await using (var engine = await facts.Open($"Data Source={dbPath}", TestHandlers.Migrate, Ct))
        {
            var openOpts = new PartitionOptions
            {
                Mode = PartitionMode.OpenOrCreate,
            };
            await using var part = await engine.OpenPartition(years, new Year(2026), openOpts, Ct);
            using var cs = part.NewChangeSet();
            var f = kind.NewFact();
            f.Set(id, 1);
            f.Set(small, 5);
            cs.Record(f);
            await cs.Save(Ct);
        }

        await using (var conn = new SqliteConnection($"Data Source={dbPath}"))
        {
            await conn.OpenAsync(Ct);
            await using var cmd = conn.CreateCommand();
            cmd.CommandText = "UPDATE facts_k0_versions SET p1 = 999999999999";
            await cmd.ExecuteNonQueryAsync(Ct);
        }

        await using var reopened = await facts.Open($"Data Source={dbPath}", TestHandlers.Migrate, Ct);
        var reopenOpts = new PartitionOptions
        {
            Mode = PartitionMode.Open,
        };
        await using var part2 = await reopened.OpenPartition(years, new Year(2026), reopenOpts, Ct);
        await Assert.ThrowsAsync<DamagedDataException>(async () =>
        {
            await using var rows = part2.QueryAllCurrent(kind, Ct);
            await foreach (var _ in rows)
            {
            }
        });
    }
}
