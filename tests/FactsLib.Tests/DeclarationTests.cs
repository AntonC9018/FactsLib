namespace FactsLib.Tests;

public sealed class DeclarationTests
{
#pragma warning disable CS8714 // The compiler warns about a nullable type too, but does not refuse it.
    [Fact]
    public void NullableTypeIsRefusedWithTheRightMethodToUse()
    {
        var kind = new FactsBuilder().AddKind("Page");

        var required = Assert.Throws<ArgumentException>(() => kind.AddProperty<int?>("Count"));
        Assert.Contains("AddOptionalProperty<Int32>", required.Message);

        var key = Assert.Throws<ArgumentException>(
            () => kind.AddProperty<int?>("Number", PropertyFlags.Key));
        Assert.Contains("use 'Int32'", key.Message);
    }
#pragma warning restore CS8714

    [Fact]
    public async Task PasswordIsRefusedWithoutCreatingTheDatabase()
    {
        using var folder = new TempFolder();
        var path = folder.PathOf("facts.db");
        var facts = new FactsBuilder();
        facts.AddKind("Page").AddProperty<int>("Number", PropertyFlags.Key);

        var error = await Assert.ThrowsAsync<ArgumentException>(
            () => facts.Open($"Data Source={path};Password=secret", TestContext.Current.CancellationToken));

        Assert.Equal(
            expected: "Databases with a password are not supported yet",
            actual: error.Message);
        Assert.False(File.Exists(path));
    }
}
