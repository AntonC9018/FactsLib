using Microsoft.Data.Sqlite;

namespace FactsLib.Tests;

public sealed record ChangedPdf([FactKey] string Path, int Size);

public sealed class MigrationTests
{
    [Fact]
    public async Task MigrationsAndErrorPaths_ThrowExpectedExceptions()
    {
        CancellationToken ct = TestContext.Current.CancellationToken;
        using var temp = new TempFolder();
        string scanDir = temp.CreateSubfolder("scans");
        temp.WriteFile(directory: scanDir, name: "exists.pdf", "content"u8);
        string dbPath = temp.PathOf("errors.db");

        // 1. New DB needs migration -> Migrate -> false -> reopen with same schema is false.
        var v1 = new FactsBuilder();
        v1.InputFolder("theses");
        v1.PartitionKey<Year>();
        v1.Kind<Pdf>();

        await using (FactsEngine e = await v1.Open($"Data Source={dbPath}", ct))
        {
            Assert.True(e.NeedsMigration);
            await e.Migrate(ct);
            Assert.False(e.NeedsMigration);
        }

        var v1Again = new FactsBuilder();
        InputFolder folderAgain = v1Again.InputFolder("theses");
        PartitionKey<Year> yearsAgain = v1Again.PartitionKey<Year>();
        v1Again.Kind<Pdf>();

        await using (FactsEngine e = await v1Again.Open($"Data Source={dbPath}", ct))
        {
            Assert.False(e.NeedsMigration);
            var opts = new PartitionOptions
            {
                Mode = PartitionMode.OpenOrCreate,
            };
            opts.InputFolders[folderAgain] = scanDir;
            await using Partition part = await e.OpenPartition(yearsAgain, new Year(2026), opts, ct);

            // Missing input file throws InputFileException with matching Path.
            InputFileException fileEx = await Assert.ThrowsAsync<InputFileException>(() =>
                part.InputFile(folderAgain, "does-not-exist.pdf", ct));
            Assert.Contains(
                expectedSubstring: "does-not-exist.pdf",
                actualString: fileEx.Path,
                comparisonType: StringComparison.Ordinal);
            // "File not found" is 2 on both Linux and Windows.
            Assert.Equal(expected: 2, actual: fileEx.OsErrorCode);

            // The operating system reports nothing about a folder that the partition was not given.
            var noFolders = new PartitionOptions
            {
                Mode = PartitionMode.OpenOrCreate,
            };
            await using Partition withoutFolder = await e.OpenPartition(yearsAgain, new Year(2027), noFolders, ct);
            InputFileException noFolder = await Assert.ThrowsAsync<InputFileException>(() =>
                withoutFolder.InputFile(folderAgain, "exists.pdf", ct));
            Assert.Null(noFolder.OsErrorCode);

            // Cancelled token throws OperationCanceledException.
            using var cts = new CancellationTokenSource();
            await cts.CancelAsync();
            await Assert.ThrowsAsync<OperationCanceledException>(() =>
                part.InputFile(folderAgain, "exists.pdf", cts.Token));

            FileContent f = await part.InputFile(folderAgain, "exists.pdf", ct);
            using ChangeSet cs = part.NewChangeSet();
            cs.Record(new Pdf("exists.pdf", f));
            await cs.Save(ct);
        }

        // 2. Reopen with incompatible schema -> NeedsMigration true -> Migrate throws MigrationRefusedException.
        var v2 = new FactsBuilder();
        v2.InputFolder("theses");
        v2.PartitionKey<Year>();
        FactKindBuilder<ChangedPdf> changed = v2.AddKind<ChangedPdf>("Pdf");
        changed.AddProperty<string>("Path", PropertyFlags.Key);
        changed.AddProperty<int>("Size");

        await using (FactsEngine e = await v2.Open($"Data Source={dbPath}", ct))
        {
            Assert.True(e.NeedsMigration);
            await Assert.ThrowsAsync<MigrationRefusedException>(() => e.Migrate(ct));
        }

        // 3. Tamper with stored version integrity column -> reading throws DamagedDataException.
        using (var conn = new SqliteConnection($"Data Source={dbPath}"))
        {
            await conn.OpenAsync(ct);
            using SqliteCommand findTable = conn.CreateCommand();
            findTable.CommandText = "SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE '%_versions' LIMIT 1;";
            string? versionsTable = (string?) await findTable.ExecuteScalarAsync(ct);
            Assert.NotNull(versionsTable);

            using SqliteCommand corrupt = conn.CreateCommand();
            corrupt.CommandText = $"UPDATE {versionsTable} SET integrity = zeroblob(32);";
            int updated = await corrupt.ExecuteNonQueryAsync(ct);
            Assert.True(updated > 0);
        }

        var v1Tampered = new FactsBuilder();
        InputFolder folderTampered = v1Tampered.InputFolder("theses");
        PartitionKey<Year> yearsTampered = v1Tampered.PartitionKey<Year>();
        v1Tampered.Kind<Pdf>();

        await using (FactsEngine e = await v1Tampered.Open($"Data Source={dbPath}", ct))
        {
            var opts = new PartitionOptions
            {
                Mode = PartitionMode.Open,
            };
            opts.InputFolders[folderTampered] = scanDir;
            await using Partition part = await e.OpenPartition(yearsTampered, new Year(2026), opts, ct);
            await Assert.ThrowsAsync<DamagedDataException>(async () =>
            {
                await using var pdfs = part.QueryAllCurrent<Pdf>(ct);
                await foreach (Accessor<Pdf> _ in pdfs)
                {
                }
            });
        }
    }
}
