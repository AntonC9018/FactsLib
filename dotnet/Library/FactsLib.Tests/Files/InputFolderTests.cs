namespace FactsLib.Tests;

public sealed class InputFolderTests
{
    [Fact]
    public async Task ForeignInputFolder_RejectedByOpenPartitionAndInputFile()
    {
        CancellationToken ct = TestContext.Current.CancellationToken;
        using var temp = new TempFolder();
        string scanDir = temp.CreateSubfolder("scans");
        temp.WriteFile(directory: scanDir, name: "doc.pdf", "pdf-bytes"u8);
        string dbPath = temp.PathOf("folder-ownership.db");

        var otherBuilder = new FactsBuilder();
        InputFolder foreignDocs = otherBuilder.InputFolder("docs");

        var facts = new FactsBuilder();
        InputFolder ownDocs = facts.InputFolder("docs");
        PartitionKey<Year> years = facts.PartitionKey<Year>();
        facts.Kind<Pdf>();

        await using FactsEngine engine = await facts.Open($"Data Source={dbPath}", ct);
        await engine.Migrate(ct);

        var foreignOpts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        foreignOpts.InputFolders[foreignDocs] = scanDir;
        await Assert.ThrowsAsync<ArgumentException>(() =>
            engine.OpenPartition(years, new Year(2026), foreignOpts, ct));

        var ownOpts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
        };
        ownOpts.InputFolders[ownDocs] = scanDir;
        await using Partition part = await engine.OpenPartition(years, new Year(2026), ownOpts, ct);

        await Assert.ThrowsAsync<ArgumentException>(() =>
            part.InputFile(foreignDocs, "doc.pdf", ct));

        FileContent valid = await part.InputFile(ownDocs, "doc.pdf", ct);
        Assert.Equal(expected: ownDocs, actual: valid.Folder);
    }
}
