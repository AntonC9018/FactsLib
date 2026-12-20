using System.Collections.Immutable;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;

namespace FactsLib.SourceGenerator.Tests;

public sealed class FactsGeneratorTests
{
    [Fact]
    public void DraftUseCs_GeneratesAndCompilesWithoutErrors()
    {
        string useSource = CompilationHelper.ReadRepoFile("docs/api/draft/cs/Use.cs");

        GeneratorRunOutput run = CompilationHelper.RunGenerator(useSource);
        CSharpCompilation output = run.OutputCompilation;
        ImmutableArray<Diagnostic> genDiags = run.GeneratorDiagnostics;
        string? generated = run.GeneratedSource;

        Assert.Empty(genDiags);
        Assert.NotNull(generated);

        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(output.GetDiagnostics(TestContext.Current.CancellationToken));
        Assert.True(
            errors.IsEmpty,
            $"Expected zero compilation errors but got:\n{string.Join("\n", errors)}\n\nGenerated:\n{generated}");

        // Verify expected shape declarations and registrations.
        Assert.Contains("FactShape<global::Pdf>", generated);
        Assert.Contains("FactShape<global::Page>", generated);
        Assert.Contains("FactShape<global::Classification>", generated);
        Assert.Contains("NestedShape<global::PageKey>", generated);
        Assert.Contains("PartitionKeyShape<global::Year>", generated);
        Assert.Contains("p.Add<string>(\"Key.Pdf\", global::FactsLib.PropertyFlags.Key);", generated);
        Assert.Contains("p.Add<int>(\"Key.Number\", global::FactsLib.PropertyFlags.Key);", generated);
        Assert.Contains("p.Add<global::FactsLib.FileContent>(\"Image\", global::FactsLib.PropertyFlags.None);", generated);
        Assert.Contains("p.AddOptional<string>(\"Name\");", generated);
        Assert.Contains("p.AddOptional<int>(\"Count\");", generated);
        Assert.Contains("ModuleInitializer", generated);
    }

    [Fact]
    public void Accessibility_MatchesFactTypeAccessibility()
    {
        const string source = """
            using FactsLib;

            namespace Sample;

            [FactKind]
            public sealed record PublicFact([FactKey] int Id, string Name);

            [FactKind]
            internal sealed record InternalFact([FactKey] int Id, string Name);
            """;

        GeneratorRunOutput run = CompilationHelper.RunGenerator(source);
        CSharpCompilation output = run.OutputCompilation;
        ImmutableArray<Diagnostic> genDiags = run.GeneratorDiagnostics;
        string? generated = run.GeneratedSource;

        Assert.Empty(genDiags);
        Assert.NotNull(generated);
        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(output.GetDiagnostics(TestContext.Current.CancellationToken));
        Assert.Empty(errors);

        Assert.Contains("public static class FactsLibGeneratedExtensions_", generated);
        Assert.Contains("internal static class FactsLibGeneratedExtensions_", generated);
    }

    [Fact]
    public void Namespaces_NamedNestedAndGlobal_CompileCleanly()
    {
        const string source = """
            using FactsLib;

            [FactKind]
            public sealed record GlobalFact([FactKey] string Id, int Count);

            namespace MyApp.Domain
            {
                public sealed class Outer
                {
                    [FactKind]
                    public sealed record NestedFact([FactKey] long Id, InnerKey Meta);

                    public readonly record struct InnerKey(string Code, int Version);
                }
            }
            """;

        GeneratorRunOutput run = CompilationHelper.RunGenerator(source);
        CSharpCompilation output = run.OutputCompilation;
        ImmutableArray<Diagnostic> genDiags = run.GeneratorDiagnostics;
        string? generated = run.GeneratedSource;

        Assert.Empty(genDiags);
        Assert.NotNull(generated);

        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(output.GetDiagnostics(TestContext.Current.CancellationToken));
        Assert.True(
            errors.IsEmpty,
            $"Expected zero compilation errors but got:\n{string.Join("\n", errors)}\n\nGenerated:\n{generated}");

        Assert.Contains("namespace MyApp.Domain", generated);
        Assert.Contains("global::GlobalFact", generated);
        Assert.Contains("global::MyApp.Domain.Outer.NestedFact", generated);
        Assert.Contains("global::MyApp.Domain.Outer.InnerKey", generated);
    }

    [Fact]
    public void MultipleKeysAndObjectInitializer_GenerateTupleKeyAndInitializer()
    {
        const string source = """
            using FactsLib;

            namespace Sample;

            [FactKind]
            public sealed class MultiKeyFact
            {
                [FactKey]
                public required string Tenant { get; init; }

                [FactKey]
                public required int Number { get; init; }

                public DateOnly Date { get; init; }
                public Guid? CorrelationId { get; init; }
                public Hash<string>? Digest { get; init; }
                public Fingerprint<byte[]>? Print { get; init; }
                public byte[]? Payload { get; init; }
            }

            public static class Caller
            {
                public static void Test()
                {
                    FactKey<MultiKeyFact, (string, int)> key = MultiKeyFact.NewKey("acme", 42);
                    _ = key;
                }
            }
            """;

        GeneratorRunOutput run = CompilationHelper.RunGenerator(source);
        CSharpCompilation output = run.OutputCompilation;
        ImmutableArray<Diagnostic> genDiags = run.GeneratorDiagnostics;
        string? generated = run.GeneratedSource;

        Assert.Empty(genDiags);
        Assert.NotNull(generated);

        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(output.GetDiagnostics(TestContext.Current.CancellationToken));
        Assert.True(
            errors.IsEmpty,
            $"Expected zero compilation errors but got:\n{string.Join("\n", errors)}\n\nGenerated:\n{generated}");

        Assert.Contains(expectedSubstring: "KeyShape<(string, int)>", actualString: generated);
        Assert.Contains(expectedSubstring: "NewKey(string tenant, int number)", actualString: generated);
    }
}
