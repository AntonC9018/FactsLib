using FactsLib.Native;
using Microsoft.Data.Sqlite;

namespace FactsLib.Tests;

public sealed class FactsSqliteTests
{
    [Fact]
    public void EngineUsesTheSqliteOfTheProgram()
    {
        var version = FactsSqlite.GetVersion();
        Assert.Equal(expected: new SqliteVersion(major: 3, minor: 55, patch: 0), actual: version);
        Assert.Equal(expected: ReadVersionOfProgram(), actual: version.ToString());

        var code = NativeMethods.SqliteInfo(out var source, out _, out _);
        Assert.Equal(expected: FactsErrorCode.Ok, actual: code);
        Assert.Equal(expected: SqliteSource.Host, actual: source);
    }

    [Fact]
    public void BundledSqliteIsRefusedAfterwards()
    {
        _ = FactsSqlite.GetVersion();
        var code = NativeMethods.UseBundledSqlite(out var error);
        Assert.Equal(expected: FactsErrorCode.SqliteAlreadyChosen, actual: code);
        Assert.IsType<InvalidOperationException>(error.ToException(code));
    }

    private static string ReadVersionOfProgram()
    {
        using var connection = new SqliteConnection("Data Source=:memory:");
        connection.Open();
        return connection.ServerVersion;
    }
}
