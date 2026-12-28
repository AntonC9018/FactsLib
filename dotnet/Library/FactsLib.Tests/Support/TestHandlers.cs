namespace FactsLib.Tests;

internal static class TestHandlers
{
    /// <summary>Migrates the database, and fails if its files are missing.</summary>
    internal static OpenHandlers Migrate { get; } = new()
    {
        OnMigrationNeeded = (migration, ct) => migration.Migrate(ct),
        OnFilesFolderMissing = (files, _) =>
        {
            Assert.Fail($"The files folder '{files.Folder}' is missing.");
            return Task.CompletedTask;
        },
    };

    /// <summary>Fails if the database cannot be used as it is.</summary>
    internal static OpenHandlers None { get; } = new()
    {
        OnMigrationNeeded = (_, _) =>
        {
            Assert.Fail("The database needs migration.");
            return Task.CompletedTask;
        },
        OnFilesFolderMissing = Migrate.OnFilesFolderMissing,
    };
}
