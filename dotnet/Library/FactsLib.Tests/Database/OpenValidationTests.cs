namespace FactsLib.Tests;

public sealed class OpenValidationTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Fact]
    public async Task OpenAndPartitionValidation_RejectUnsupportedSettingsAndEmptyFolders()
    {
        using var temp = new TempFolder();
        var dbPath = temp.PathOf("validate.db");

        var facts = new FactsBuilder();
        var years = facts.PartitionKey<Year>();
        var folder = facts.InputFolder("docs");
        facts.Kind<MultiKeyRuntimeFact>();

        Assert.Throws<ArgumentException>(() => new FactsBuilder().PartitionKey<FactFile>());

        await Assert.ThrowsAsync<ArgumentException>(() =>
            facts.Open("Data Source=:memory:;Cache=Shared", TestHandlers.Migrate, Ct));
        await Assert.ThrowsAsync<ArgumentException>(() =>
            facts.Open($"Data Source={dbPath};Mode=Memory", TestHandlers.Migrate, Ct));
        var memoryFacts = new FactsBuilder();
        await using var memory = await memoryFacts.Open("Data Source=:memory:;Cache=Private", TestHandlers.Migrate, Ct);
        foreach (var badTimeout in new[] { -5, 2_147_484, 5_000_000 })
        {
            var timeoutError = await Assert.ThrowsAsync<ArgumentOutOfRangeException>(() =>
                facts.Open($"Data Source={dbPath};Default Timeout={badTimeout}", TestHandlers.Migrate, Ct));
            Assert.Equal(expected: "connectionString", actual: timeoutError.ParamName);
            Assert.Contains(expectedSubstring: "Default Timeout", actualString: timeoutError.Message);
            Assert.DoesNotContain(expectedSubstring: "BusyTimeout", actualString: timeoutError.Message);
        }
        await using (var maxTimeout = await memoryFacts.Open("Data Source=:memory:;Default Timeout=2147483", TestHandlers.Migrate, Ct))
        {
        }

        const string ignoredSettings = "Cache=Shared;Pooling=False;Foreign Keys=False;Recursive Triggers=True";
        await using var engine = await facts.Open($"Data Source={dbPath};{ignoredSettings}", TestHandlers.Migrate, Ct);

        var badFolderOpts = new PartitionOptions
        {
            Mode = PartitionMode.OpenOrCreate,
            InputFolders =
            {
                [folder] = string.Empty,
            },
        };
        await Assert.ThrowsAsync<ArgumentException>(() =>
            engine.OpenPartition(years, new Year(2026), badFolderOpts, Ct));
    }
}
