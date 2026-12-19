namespace FactsLib.OldSqlite.Tests;

public sealed class OldSqliteTests
{
    [Fact]
    public void OldSqliteIsRefusedEachTime()
    {
        for (var attempt = 0; attempt < 2; attempt++)
        {
            var exception = Assert.Throws<SqliteTooOldException>(() => FactsSqlite.GetVersion());
            Assert.Equal(expected: new Version(major: 3, minor: 53, build: 4), actual: exception.Found);
            Assert.Equal(expected: new Version(major: 3, minor: 55, build: 0), actual: exception.Required);
        }
    }
}
