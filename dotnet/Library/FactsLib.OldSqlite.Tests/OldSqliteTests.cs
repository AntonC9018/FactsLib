using FactsLib.Native;
using Microsoft.Data.Sqlite;

namespace FactsLib.OldSqlite.Tests;

public sealed class OldSqliteTests
{
    /// <summary>One test, because the first step needs a process that has not loaded the engine.</summary>
    [Fact]
    public void OldSqliteIsRefusedForGood()
    {
        // SQLite unloads an extension that fails, but the engine must not forget the refusal.
        LoadIntoSqlite();
        var code = NativeMethods.UseBundledSqlite(out var error);
        Assert.Equal(expected: FactsErrorCode.SqliteTooOld, actual: code);
        var exception = error.ToException(code);
        var refusal = Assert.IsType<SqliteTooOldException>(exception);
        AssertRefused(refusal);

        for (var attempt = 0; attempt < 2; attempt++)
        {
            var repeated = Assert.Throws<SqliteTooOldException>(() => FactsSqlite.GetVersion());
            AssertRefused(repeated);
        }
    }

    private static void LoadIntoSqlite()
    {
        var name = "libfacts";
        if (OperatingSystem.IsWindows())
        {
            name = "facts";
        }
        var path = Path.Combine(AppContext.BaseDirectory, name);
        using var connection = new SqliteConnection("Data Source=:memory:");
        connection.Open();
        var exception = Assert.Throws<SqliteException>(
            () => connection.LoadExtension(file: path, proc: "sqlite3_facts_init"));
        Assert.Contains(
            expectedSubstring: "too old for the engine",
            actualString: exception.Message,
            StringComparison.Ordinal);
    }

    private static void AssertRefused(SqliteTooOldException exception)
    {
        Assert.Equal(expected: new SqliteVersion(major: 3, minor: 53, patch: 4), actual: exception.Found);
        Assert.Equal(expected: new SqliteVersion(major: 3, minor: 55, patch: 0), actual: exception.Required);
    }
}
