using SourceGeneration.Testing.LocalNuGet;

namespace FactsLib.Package.Tests;

/// <summary>
/// Builds programs that use the package, without Rust. Tests the packages in the folder
/// PACKAGE_TESTING_DIRECTORY, or else a new one that works only on this computer.
/// </summary>
public sealed class ConsumerTests
{
    private const string ExpectedOutput = "The engine uses SQLite 3.55.0";
    private const string ExpectedGreetingOutput = "Round-tripped greeting: hello from source generator";

    [Fact]
    public Task ProgramRuns()
    {
        return TestConsumerAsync(
            name: nameof(ProgramRuns),
            async consumer =>
            {
                var result = await consumer.RunDotNetAsync(["run"]);
                Assert.Contains(
                    expectedSubstring: ExpectedOutput,
                    actualString: result.StandardOutput);
                Assert.Contains(
                    expectedSubstring: ExpectedGreetingOutput,
                    actualString: result.StandardOutput);
            });
    }

    [Fact]
    public Task PublishedProgramRuns()
    {
        return TestConsumerAsync(
            name: nameof(PublishedProgramRuns),
            async consumer =>
            {
                await consumer.RunDotNetAsync(
                [
                    "publish",
                    "--use-current-runtime",
                    "--no-self-contained",
                    "--output",
                    "published",
                ]);
                var result = await consumer.RunDotNetAsync(["exec", "published/SqliteVersion.dll"]);
                Assert.Contains(
                    expectedSubstring: ExpectedOutput,
                    actualString: result.StandardOutput);
                Assert.Contains(
                    expectedSubstring: ExpectedGreetingOutput,
                    actualString: result.StandardOutput);
            });
    }

    private static async Task TestConsumerAsync(string name, Func<PackageConsumer, Task> verify)
    {
        var tester = await LocalNuGetPackageTester.CreateAsync();
        var test = new PackageConsumptionTestBuilder(name)
            .AllowNuGetOrg()
            .AddPackage("dotnet/Library/FactsLib/FactsLib.csproj")
            .AddProjectConsumer(
                "dotnet/Package/Consumers/SqliteVersion",
                consumer => consumer.BlockCommands("cargo", "rustc").Verify(verify))
            .Build();
        await tester.AssertAsync(test, TestContext.Current.CancellationToken);
    }
}
