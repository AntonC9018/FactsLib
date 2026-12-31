using System.Collections.Immutable;
using FactsLib.Analyzers;
using FactsLib.SourceGenerator;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.Diagnostics;

namespace FactsLib.CodeGeneration.Testing;

internal readonly record struct GeneratorRunOutput(
    CSharpCompilation OutputCompilation,
    ImmutableArray<Diagnostic> GeneratorDiagnostics,
    string? GeneratedSource,
    ImmutableArray<string> GeneratedFilters);

internal static class CompilationHelper
{
    private const string GlobalUsingsAndStubs = """
        global using System;
        global using System.Collections.Generic;
        global using System.IO;
        global using System.Linq;
        global using System.Threading;
        global using System.Threading.Tasks;
        """;

    private static readonly Lazy<ImmutableArray<MetadataReference>> BaseReferences = new(CreateBaseReferences);

    public static readonly CSharpParseOptions ParseOptions = CSharpParseOptions.Default
        .WithLanguageVersion(LanguageVersion.CSharp14);

    public static CSharpCompilation CreateCompilation(params string[] sources)
    {
        return CreateCompilation(treatWarningsAsErrors: false, sources);
    }

    public static CSharpCompilation CreateCompilation(bool treatWarningsAsErrors, params string[] sources)
    {
        var trees = new List<SyntaxTree>
        {
            CSharpSyntaxTree.ParseText(text: GlobalUsingsAndStubs, options: ParseOptions, path: "GlobalStubs.cs"),
        };

        for (int i = 0; i < sources.Length; i++)
        {
            string path = $"Source_{i}.cs";
            SyntaxTree tree = CSharpSyntaxTree.ParseText(text: sources[i], options: ParseOptions, path: path);
            trees.Add(tree);
        }

        ReportDiagnostic generalOption = ReportDiagnostic.Default;
        if (treatWarningsAsErrors)
        {
            generalOption = ReportDiagnostic.Error;
        }

        var options = new CSharpCompilationOptions(
            OutputKind.DynamicallyLinkedLibrary,
            nullableContextOptions: NullableContextOptions.Enable,
            generalDiagnosticOption: generalOption,
            warningLevel: 10);

        return CSharpCompilation.Create(
            assemblyName: "FactsLibGeneratorTestAssembly",
            syntaxTrees: trees,
            references: BaseReferences.Value,
            options: options);
    }

    public static GeneratorRunOutput RunGenerator(params string[] sources)
    {
        return RunGenerator(treatWarningsAsErrors: false, sources);
    }

    public static GeneratorRunOutput RunGenerator(bool treatWarningsAsErrors, params string[] sources)
    {
        CSharpCompilation input = CreateCompilation(treatWarningsAsErrors, sources);
        return RunGenerator(input);
    }

    public static GeneratorRunOutput RunGenerator(CSharpCompilation input)
    {
        var generator = new FactsGenerator();
        var filterGenerator = new FilterGenerator();
        GeneratorDriver driver = CSharpGeneratorDriver.Create(
            generators: [generator.AsSourceGenerator(), filterGenerator.AsSourceGenerator()],
            parseOptions: ParseOptions);

        driver = driver.RunGeneratorsAndUpdateCompilation(
            compilation: input,
            outputCompilation: out Compilation outputCompilation,
            diagnostics: out ImmutableArray<Diagnostic> generatorDiagnostics);

        GeneratorDriverRunResult runResult = driver.GetRunResult();
        string? generated = ReadSources(runResult.Results[0]).FirstOrDefault();
        ImmutableArray<string> filters = ReadSources(runResult.Results[1]);
        return new GeneratorRunOutput(
            (CSharpCompilation) outputCompilation,
            generatorDiagnostics,
            generated,
            filters);
    }

    private static ImmutableArray<string> ReadSources(GeneratorRunResult result)
    {
        return result.GeneratedSources
            .Select(static source => source.SourceText.ToString())
            .ToImmutableArray();
    }

    public static async Task<ImmutableArray<Diagnostic>> RunAnalyzerAsync(
        CancellationToken ct,
        params string[] sources)
    {
        GeneratorRunOutput result = RunGenerator(sources);
        ImmutableArray<DiagnosticAnalyzer> analyzers =
            [new ConditionAnalyzer(), new FactsUsageAnalyzer(), new UndisposedResultAnalyzer()];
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
            .Append(MetadataReference.CreateFromFile(typeof(FactsBuilder).Assembly.Location))
            .ToImmutableArray();
    }
}
