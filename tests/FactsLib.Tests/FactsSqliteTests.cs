using FactsLib.Native;
using Microsoft.Data.Sqlite;

namespace FactsLib.Tests;

public sealed class FactsSqliteTests
{
    [Fact]
    public void EngineUsesTheSqliteOfTheProgram()
    {
        var version = FactsSqlite.GetVersion();
        Assert.Equal(expected: new Version(3, 55, 0), actual: version);
        Assert.Equal(expected: ReadVersionOfProgram(), actual: version);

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

    private static Version ReadVersionOfProgram()
    {
        using var connection = new SqliteConnection("Data Source=:memory:");
        connection.Open();
        return Version.Parse(connection.ServerVersion);
    }
}
