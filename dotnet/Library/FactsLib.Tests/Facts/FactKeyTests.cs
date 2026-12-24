namespace FactsLib.Tests;

public sealed record CompositeRefKey(string A, int B);

[FactKind]
public sealed record FactWithCompositeRefKey([FactKey] CompositeRefKey Key, string Label);

public sealed class FactKeyTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Fact]
    public async Task GeneratedNewKeyVariantsAndSavedChangeSetReuse()
    {
        Assert.Throws<ArgumentNullException>(() => FactWithCompositeRefKey.NewKey((CompositeRefKey) null!));

        using var temp = new TempFolder();
        var facts = new FactsBuilder();
        var years = facts.PartitionKey<Year>();
        facts.Kind<FactWithCompositeRefKey>();
        facts.Kind<MultiKeyRuntimeFact>();

        var dbPath = temp.PathOf("keys.db");
        var dbConn = $"Data Source={dbPath}";
        await using var engine = await facts.Open(dbConn, Ct);
        await engine.Migrate(Ct);
        var openOpts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        await using var part = await engine.OpenPartition(years, new Year(2026), openOpts, Ct);

        using (var cs = part.NewChangeSet())
        {
            var refKeyA = new CompositeRefKey("a", 1);
            var refKeyB = new CompositeRefKey("b", 2);
            cs.Record(new FactWithCompositeRefKey(refKeyA, "first"));
            cs.Record(new FactWithCompositeRefKey(refKeyB, "second"));
            cs.Record(new MultiKeyRuntimeFact(Group: "g1", 10, Value: "ten"));
            cs.Record(new MultiKeyRuntimeFact(Group: "g1", 20, Value: "twenty"));
            await cs.Save(Ct);

            // Reusing a saved ChangeSet must fail with InvalidOperationException.
            Assert.Throws<InvalidOperationException>(() =>
            {
                cs.Record(new MultiKeyRuntimeFact(Group: "g2", 1, Value: "nope"));
            });
            Assert.Throws<InvalidOperationException>(() =>
            {
                cs.Retract(MultiKeyRuntimeFact.NewKey("g1", 10));
            });
            Assert.Throws<InvalidOperationException>(() =>
            {
                cs.Rescan([new MultiKeyRuntimeFact(Group: "g1", 10, Value: "ten")]);
            });
            await Assert.ThrowsAsync<InvalidOperationException>(() => cs.Save(Ct));
        }

        // Retract using: composite value NewKey, in-place Accessor NewKey, multi-key NewKey, and snapshotted FactKey.
        Accessor<FactWithCompositeRefKey> secondAccessor = default;
        await using var found = part.QueryAllCurrent<FactWithCompositeRefKey>(Ct);
        await foreach (var item in found)
        {
            if (item.Key.B == 2)
            {
                secondAccessor = item;
            }
        }

        FactKey<MultiKeyRuntimeFact> snapTyped = MultiKeyRuntimeFact.NewKey("g1", 10);
        FactKey snapUntyped = MultiKeyRuntimeFact.NewKey("g1", 20);
        using (var cs = part.NewChangeSet())
        {
            var retractKeyA = FactWithCompositeRefKey.NewKey(new CompositeRefKey("a", 1));
            cs.Retract(retractKeyA);
            cs.Retract(FactWithCompositeRefKey.NewKey(secondAccessor.Key));
            cs.Retract(snapTyped);
            cs.Retract(snapUntyped);
            var counts = await cs.Save(Ct);
            Assert.Equal(expected: new ChangeCounts(Added: 0, Changed: 0, Retracted: 4, Unchanged: 0), actual: counts);
        }
    }
}
