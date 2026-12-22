using System.Collections.Immutable;
using FactsLib.CodeGeneration.Testing;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;

namespace FactsLib.SourceGenerator.Tests;

public sealed class GeneratedAccessibilityTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Theory]
    [InlineData("enum E { X }", "internal E Kind { get; init; }")]
    [InlineData("sealed record N(int A);", "internal N? Nested { get; init; }")]
    [InlineData("record struct K(int A);", "[FactKey] internal K Key { get; init; }")]
    public void PublicKindWithAnInternalMember_Compiles(string type, string member)
    {
        string source = $$"""
            using FactsLib;

            {{type}}

            [FactKind]
            public sealed class Page
            {
                [FactKey]
                public required string Path { get; init; }

                {{member}}
            }
            """;
        GeneratorRunOutput run = CompilationHelper.RunGenerator(treatWarningsAsErrors: true, source);
        AssertCompiles(run);
    }

    [Theory]
    [InlineData("")]
    [InlineData("[FactKind] public sealed record Image([FactKey] string Path, Size Size);")]
    public void NestedTypeOfAnotherProject_HasAccessorProperties(string kindOfLibrary)
    {
        string librarySource = $$"""
            using FactsLib;
            namespace Library;
            public sealed record Size(int Width, int Height);
            {{kindOfLibrary}}
            """;
        GeneratorRunOutput library = CompilationHelper.RunGenerator(librarySource);
        using var image = new MemoryStream();
        var emitted = library.OutputCompilation
            .WithAssemblyName("Library")
            .Emit(image, cancellationToken: Ct);
        Assert.True(emitted.Success);

        const string appSource = """
            using FactsLib;
            using Library;
            namespace App;
            [FactKind]
            public sealed record Picture([FactKey] string Path, Size Size);
            static class Reader
            {
                static int Read(Accessor<Picture> picture) => picture.Size.Width;
            }
            """;
        MetadataReference reference = MetadataReference.CreateFromImage(image.ToArray());
        CSharpCompilation app = CompilationHelper
            .CreateCompilation(appSource)
            .AddReferences(reference);
        AssertCompiles(CompilationHelper.RunGenerator(app));
    }

    [Theory]
    [InlineData("public sealed record NewKey([FactKey] string Path);", "'NewKey'")]
    [InlineData("public sealed record Page([FactKey] string Path, string Accessor);", "'Accessor'")]
    public async Task NameOfAGeneratedMember_ReportsFL0010(string kind, string name)
    {
        string source = $$"""
            using FactsLib;
            [FactKind]
            {{kind}}
            """;
        ImmutableArray<Diagnostic> diagnostics = await CompilationHelper.RunAnalyzerAsync(Ct, source);
        Diagnostic diagnostic = Assert.Single(CompilationHelper.GetErrors(diagnostics));
        Assert.Equal(expected: "FL0010", actual: diagnostic.Id);
        Assert.Contains(
            expectedSubstring: name,
            actualString: diagnostic.GetMessage(),
            comparisonType: StringComparison.Ordinal);
    }

    private static void AssertCompiles(GeneratorRunOutput run)
    {
        ImmutableArray<Diagnostic> diagnostics = run.OutputCompilation.GetDiagnostics(Ct);
        Assert.Empty(CompilationHelper.GetErrors(diagnostics));
    }
}
