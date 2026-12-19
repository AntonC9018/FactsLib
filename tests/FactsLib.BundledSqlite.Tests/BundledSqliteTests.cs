using FactsLib.Native;
using Microsoft.Data.Sqlite;

namespace FactsLib.BundledSqlite.Tests;

public sealed class BundledSqliteTests
{
    [Fact]
    public void BundledSqliteStaysChosen()
    {
        AssertInfo(SqliteSource.None, expectedVersion: default);

        var code = NativeMethods.UseBundledSqlite(out _);
        Assert.Equal(expected: FactsErrorCode.Ok, actual: code);
        var bundled = new SqliteVersion(major: 3, minor: 55, patch: 0);
        AssertInfo(SqliteSource.Bundled, expectedVersion: bundled);

        var exception = Assert.Throws<SqliteException>(() => FactsSqlite.GetVersion());
        Assert.Contains(
            expectedSubstring: "already uses another copy",
            actualString: exception.Message,
            StringComparison.Ordinal);
    }

    private static void AssertInfo(SqliteSource expectedSource, SqliteVersion expectedVersion)
    {
        var code = NativeMethods.SqliteInfo(out var source, out var version, out _);
        Assert.Equal(expected: FactsErrorCode.Ok, actual: code);
        Assert.Equal(expected: expectedSource, actual: source);
        Assert.Equal(expected: expectedVersion, actual: version);
    }
}
