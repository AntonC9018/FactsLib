namespace FactsLib.Tests;

public sealed class InvalidTextTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Fact]
    public void UnpairedUtf16Surrogates_AreRejected()
    {
        const string bad = "\uD800";
        Assert.Throws<InvalidTextException>(() => Hash.Of(bad));
        Assert.Throws<InvalidTextException>(() => Fingerprint.Of(bad));

        var facts = new FactsBuilder();
        var builder = facts.AddKind("Item");
        var key = builder.AddProperty<string>("Key", PropertyFlags.Key);
        FactKind kind = builder;
        var fact = kind.NewFact();
        Assert.Throws<InvalidTextException>(() => fact.Set(key, bad));
    }

    [Fact]
    public async Task UnpairedSurrogate_IsRejectedWhenRecordingAFactAndReadingAnInputFile()
    {
        const string bad = "\uD800";
        using var temp = new TempFolder();
        var facts = new FactsBuilder();
        var years = facts.PartitionKey<Year>();
        var folder = facts.InputFolder("docs");
        FactKind<ComputedCollisionFact> kind = facts.Kind<ComputedCollisionFact>();

        var dbPath = temp.PathOf("surrogate.db");
        await using var engine = await facts.Open($"Data Source={dbPath}", Ct);
        await engine.Migrate(Ct);
        var openOpts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
            InputFolders =
            {
                [folder] = temp.PathOf("docs"),
            },
        };
        await using var part = await engine.OpenPartition(years, new Year(2026), openOpts, Ct);

        using var cs = part.NewChangeSet();
        var fact = new ComputedCollisionFact(Id: 1, OptId: null, Text: bad);
        Assert.Throws<InvalidTextException>(() => cs.Record(kind.NewFact(fact)));
        await Assert.ThrowsAsync<InvalidTextException>(() => part.InputFile(folder, bad, Ct));
    }
}
