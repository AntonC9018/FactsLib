using System.Collections.Immutable;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.Diagnostics;

namespace FactsLib.SourceGenerator.Tests;

internal readonly record struct GeneratorRunOutput(
    CSharpCompilation OutputCompilation,
    ImmutableArray<Diagnostic> GeneratorDiagnostics,
    string? GeneratedSource);

internal static class CompilationHelper
{
    private const string GlobalUsingsAndStubs = """
        global using System;
        global using System.Collections.Generic;
        global using System.IO;
        global using System.Linq;
        global using System.Threading;
        global using System.Threading.Tasks;

        namespace CodingRules
        {
            [AttributeUsage(AttributeTargets.Struct | AttributeTargets.Class)]
            internal sealed class ConfigurationBuilderAttribute : Attribute;
        }
        """;

    private static readonly Lazy<string> DraftLibSource = new(() => ReadRepoFile("docs/api/draft/lib/Lib.cs"));
    private static readonly Lazy<string> DraftShapeSource = new(() => ReadRepoFile("docs/api/draft/lib/Shape.cs"));
    private static readonly Lazy<ImmutableArray<MetadataReference>> BaseReferences = new(CreateBaseReferences);

    public static readonly CSharpParseOptions ParseOptions = CSharpParseOptions.Default
        .WithLanguageVersion(LanguageVersion.CSharp14);

    public static string ReadRepoFile(string relativePath)
    {
        string? dir = AppContext.BaseDirectory;
        while (dir is not null)
        {
            string candidate = Path.Combine(dir, relativePath);
            if (File.Exists(candidate))
            {
                return File.ReadAllText(candidate);
            }

            dir = Directory.GetParent(dir)?.FullName;
        }

        throw new FileNotFoundException(message: "Could not locate repository file.", fileName: relativePath);
    }

    public static CSharpCompilation CreateCompilation(params string[] sources)
    {
        var trees = new List<SyntaxTree>
        {
            CSharpSyntaxTree.ParseText(text: GlobalUsingsAndStubs, options: ParseOptions, path: "GlobalStubs.cs"),
            CSharpSyntaxTree.ParseText(text: DraftLibSource.Value, options: ParseOptions, path: "Lib.cs"),
            CSharpSyntaxTree.ParseText(text: DraftShapeSource.Value, options: ParseOptions, path: "Shape.cs"),
        };

        for (int i = 0; i < sources.Length; i++)
        {
            string path = $"Source_{i}.cs";
            SyntaxTree tree = CSharpSyntaxTree.ParseText(text: sources[i], options: ParseOptions, path: path);
            trees.Add(tree);
        }

        var options = new CSharpCompilationOptions(
            OutputKind.DynamicallyLinkedLibrary,
            nullableContextOptions: NullableContextOptions.Enable);

        return CSharpCompilation.Create(
            assemblyName: "FactsLibGeneratorTestAssembly",
            syntaxTrees: trees,
            references: BaseReferences.Value,
            options: options);
    }

    public static GeneratorRunOutput RunGenerator(params string[] sources)
    {
        CSharpCompilation input = CreateCompilation(sources);
        var generator = new FactsGenerator();
        GeneratorDriver driver = CSharpGeneratorDriver.Create(
            generators: [generator.AsSourceGenerator()],
            parseOptions: ParseOptions);

        driver = driver.RunGeneratorsAndUpdateCompilation(
            compilation: input,
            outputCompilation: out Compilation outputCompilation,
            diagnostics: out ImmutableArray<Diagnostic> generatorDiagnostics);

        GeneratorDriverRunResult runResult = driver.GetRunResult();
        SyntaxTree? generatedTree = runResult.GeneratedTrees.FirstOrDefault();
        string? generated = generatedTree
            ?.GetText()
            .ToString();
        return new GeneratorRunOutput((CSharpCompilation) outputCompilation, generatorDiagnostics, generated);
    }

    public static async Task<ImmutableArray<Diagnostic>> RunAnalyzerAsync(
        CancellationToken ct,
        params string[] sources)
    {
        GeneratorRunOutput result = RunGenerator(sources);
        ImmutableArray<DiagnosticAnalyzer> analyzers = ImmutableArray.Create<DiagnosticAnalyzer>(new FactsUsageAnalyzer());
        CompilationWithAnalyzers withAnalyzers = result.OutputCompilation.WithAnalyzers(analyzers);
        return await withAnalyzers.GetAnalyzerDiagnosticsAsync(ct);
    }

    public static ImmutableArray<Diagnostic> GetErrors(ImmutableArray<Diagnostic> diagnostics)
    {
        return diagnostics
            .Where(static d => d.Severity == DiagnosticSeverity.Error)
            .ToImmutableArray();
    }

    private static ImmutableArray<MetadataReference> CreateBaseReferences()
    {
        string trustedAssemblies = (string) AppContext.GetData("TRUSTED_PLATFORM_ASSEMBLIES")!;
        return trustedAssemblies
            .Split(Path.PathSeparator, StringSplitOptions.RemoveEmptyEntries)
            .Select(static path => (MetadataReference) MetadataReference.CreateFromFile(path))
            .ToImmutableArray();
    }
}
