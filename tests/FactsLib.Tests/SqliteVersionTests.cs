namespace FactsLib.Tests;

public sealed class SqliteVersionTests
{
    private static readonly SqliteVersion Version = new(major: 3, minor: 55, patch: 4);
    private static readonly SqliteVersion Older = new(major: 3, minor: 54, patch: 999);

    [Fact]
    public void PartsAreKept()
    {
        Assert.Equal(expected: 3, actual: Version.Major);
        Assert.Equal(expected: 55, actual: Version.Minor);
        Assert.Equal(expected: 4, actual: Version.Patch);
    }

    [Fact]
    public void NewerVersionsAreGreater()
    {
        Assert.True(Version > Older);
        Assert.True(Version >= Older);
        Assert.True(Older < Version);
        Assert.True(Older <= Version);
        var order = Version.CompareTo(Older);
        Assert.True(order > 0);
    }

    [Theory]
    [InlineData(-1, 0, 0)]
    [InlineData(4096, 0, 0)]
    [InlineData(0, 1024, 0)]
    [InlineData(0, 0, 1024)]
    public void PartsThatDoNotFitAreRefused(int major, int minor, int patch)
    {
        Assert.Throws<ArgumentOutOfRangeException>(() => new SqliteVersion(major, minor, patch));
    }

    [Fact]
    public void FormatsWithDots()
    {
        Assert.Equal(expected: "3.55.4", actual: Version.ToString());
        Assert.Equal(expected: "SQLite 3.55.4", actual: $"SQLite {Version}");
        Assert.Throws<FormatException>(() => $"{Version:X}");

        Span<char> tooShort = stackalloc char[5];
        var written = Version.TryFormat(tooShort, out _, format: default, provider: null);
        Assert.False(written);
    }
}
