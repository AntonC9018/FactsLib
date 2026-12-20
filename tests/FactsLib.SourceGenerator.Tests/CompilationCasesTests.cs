using System.Collections.Immutable;
using Microsoft.CodeAnalysis;

namespace FactsLib.SourceGenerator.Tests;

public sealed class CompilationCasesTests
{
    private const string TypesSource = """
        using FactsLib;

        [FactKind]
        sealed record Pdf([FactKey] string Path, FileContent File);

        [FactKind]
        sealed record Page([FactKey] PageKey Key, FileContent Image);

        [FactKind]
        sealed record Classification([FactKey] PageKey Page, DocType Type, string? Name, int? Count);

        record struct PageKey(string Pdf, int Number);

        enum DocType { Title = 1, Other = 2 }

        record struct Year(int Value);
        """;

    public static TheoryData<string, string> NegativeCases
    {
        get
        {
            return new()
            {
                { "Required text set to null", "pages.AddProperty<string>(\"Name\"); p1.Set(required, null);" },
                { "Text property given a number", "p1.Set(required, 5);" },
                { "Optional int read as int", "int n = a.GetValue(count);" },
                { "Optional property in a key", "key.Set(scanner, \"x\");" },
                { "Optional property read as required", "string s = a.GetValue(name);" },
                { "Save without a token", "changes.Save();" },
                { "Non-optional text compared to null", "bool b = pdfAccessor.Path == null;" },
                { "Untyped accessor from a text accessor", "Accessor x = pdfAccessor.Path;" },
                { "Retract by a bare value", "changes.Retract(\"old.pdf\");" },
                { "Partition key passed to Retract", "changes.Retract(batches.NewKey());" },
                { "Mixed kinds in one RetractRange", "changes.RetractRange([Pdf.NewKey(\"a\"), Page.NewKey(new PageKey(\"a\", 1))]);" },
                { "Wrong partition key type", "engine.OpenPartition(years, \"2026\", options, ct);" },
                { "Fact key passed to OpenPartition", "engine.OpenPartition(Pdf.NewKey(\"a\"), options, ct);" },
                { "Property of another kind", "pdfFact.Set(dpi, 1);" },
                { "File compared by content", "year.QueryCurrent(kind, image.EqualTo(file), ct);" },
                { "Constructing FileContent", "var f = new FileContent();" },
                { "Required property checked for missing", "year.QueryCurrent(pages, dpi.IsMissing(), ct);" },
                { "File accessor compared", "year.QueryCurrent(kind, image.EqualTo(fileAccessor), ct);" },
                { "List passed to Retract", "changes.Retract(new List<FactKey>());" },
            };
        }
    }

    [Fact]
    public void BaseFixture_GeneratesAndCompilesWithoutErrors()
    {
        string badSource = BuildBadSource(statement: string.Empty);
        GeneratorRunOutput run = CompilationHelper.RunGenerator(treatWarningsAsErrors: true, TypesSource, badSource);
        Assert.Empty(run.GeneratorDiagnostics);
        Assert.NotNull(run.GeneratedSource);

        var emitResult = run.OutputCompilation.Emit(
            Stream.Null,
            cancellationToken: TestContext.Current.CancellationToken);
        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(emitResult.Diagnostics);
        string joinedErrors = string.Join("\n", errors);
        Assert.True(
            emitResult.Success && errors.IsEmpty,
            $"Expected zero compilation errors for base fixture but got:\n{joinedErrors}");
    }

    [Theory]
    [MemberData(nameof(NegativeCases))]
    public void MisuseCase_FailsToCompile(string description, string statement)
    {
        string badSource = BuildBadSource(statement);
        GeneratorRunOutput run = CompilationHelper.RunGenerator(treatWarningsAsErrors: true, TypesSource, badSource);
        Assert.Empty(run.GeneratorDiagnostics);
        Assert.NotNull(run.GeneratedSource);

        var emitResult = run.OutputCompilation.Emit(
            Stream.Null,
            cancellationToken: TestContext.Current.CancellationToken);
        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(emitResult.Diagnostics);
        string diagList = string.Join("\n", emitResult.Diagnostics);
        Assert.False(
            emitResult.Success,
            $"Expected compilation to fail for case '{description}': {statement}\nAll diagnostics:\n{diagList}");
        Assert.False(
            errors.IsEmpty,
            $"Expected at least one C# compiler error for case '{description}': {statement}\nAll diagnostics:\n{diagList}");
    }

    private static string BuildBadSource(string statement)
    {
        return $$"""
            using FactsLib;

            static class Bad
            {
                static void M(
                    FactsBuilder facts,
                    FactKind<Page> pages,
                    PropertyId<Page, int> dpi,
                    PropertyId<string> required,
                    OptionalPropertyId<int> count,
                    OptionalPropertyId<string> name,
                    OptionalPropertyId<string> scanner,
                    FactKind kind,
                    PropertyId<FileContent> image,
                    Fact p1,
                    Fact<Pdf> pdfFact,
                    Accessor a,
                    Accessor<Pdf> pdfAccessor,
                    FactKeyBuilder key,
                    ChangeSet changes,
                    PartitionKey batches,
                    PartitionKey<Year> years,
                    FactsEngine engine,
                    PartitionOptions options,
                    Partition year,
                    FileContent file,
                    Accessor<FileContent> fileAccessor,
                    CancellationToken ct)
                {
                    {{statement}}
                }
            }
            """;
    }
}
