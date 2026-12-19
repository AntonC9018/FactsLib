using FactsLib.Native;
using Microsoft.Data.Sqlite;

namespace FactsLib.BundledSqlite.Tests;

public sealed class BundledSqliteTests
{
    [Fact]
    public void BundledSqliteStaysChosen()
    {
        AssertInfo(SqliteSource.None, expectedVersion: 0);

        var code = NativeMethods.UseBundledSqlite(out _);
        Assert.Equal(expected: FactsErrorCode.Ok, actual: code);
        AssertInfo(SqliteSource.Bundled, expectedVersion: 3_055_000);

        var exception = Assert.Throws<SqliteException>(() => FactsSqlite.GetVersion());
        Assert.Contains(
            expectedSubstring: "already uses another copy",
            actualString: exception.Message,
            StringComparison.Ordinal);
    }

    private static void AssertInfo(SqliteSource expectedSource, uint expectedVersion)
    {
        var code = NativeMethods.SqliteInfo(out var source, out var version, out _);
        Assert.Equal(expected: FactsErrorCode.Ok, actual: code);
        Assert.Equal(expected: expectedSource, actual: source);
        Assert.Equal(expected: expectedVersion, actual: version);
    }
}
