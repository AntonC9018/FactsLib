using System.Collections.Immutable;
using FactsLib.Shared;
using Microsoft.CodeAnalysis;

namespace FactsLib.SourceGenerator.Tests;

public sealed class FactsUsageAnalyzerTests
{
    [Fact]
    public async Task DraftAnalyzerCases_ReportExpectedErrors()
    {
        const string source = """
            using FactsLib;

            [FactKind]
            public sealed record Pdf([FactKey] string Path);

            public static class BadUsages
            {
                public static void Run(ChangeSet changes, Accessor<Pdf> pdfAccessor)
                {
                    changes.Rescan(new List<Fact>());
                    changes.Record("oops");
                    changes.Record(pdfAccessor);
                    changes.Record(new List<Pdf>());
                }
            }
            """;

        ImmutableArray<Diagnostic> diagnostics = await CompilationHelper.RunAnalyzerAsync(
            TestContext.Current.CancellationToken,
            source);

        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(diagnostics);
        string[] ids = errors
            .Select(static d => d.Id)
            .OrderBy(static id => id, StringComparer.Ordinal)
            .ToArray();

        Assert.Equal(
            [
                DiagnosticIds.CollectionPassedToRecord,
                DiagnosticIds.UntypedFactWithoutKind,
                DiagnosticIds.AccessorPassedAsFact,
                DiagnosticIds.NotAFactKind,
            ],
            ids);

        Assert.Contains(errors, static d => d.Id == DiagnosticIds.CollectionPassedToRecord && d
            .GetMessage()
            .Contains("RecordRange", StringComparison.Ordinal));
        Assert.Contains(errors, static d => d.Id == DiagnosticIds.UntypedFactWithoutKind && d
            .GetMessage()
            .Contains("Rescan(kind, facts)", StringComparison.Ordinal));
        Assert.Contains(errors, static d => d.Id == DiagnosticIds.AccessorPassedAsFact && d
            .GetMessage()
            .Contains("GetValue()", StringComparison.Ordinal));
        Assert.Contains(errors, static d => d.Id == DiagnosticIds.NotAFactKind && d
            .GetMessage()
            .Contains("string", StringComparison.Ordinal));
    }

    [Fact]
    public async Task FactKeyPassedToRecord_ReportsFL0004()
    {
        const string source = """
            using FactsLib;

            [FactKind]
            public sealed record Pdf([FactKey] string Path);

            public static class BadKey
            {
                public static void Run(ChangeSet changes)
                {
                    changes.Record(Pdf.NewKey("a.pdf"));
                }
            }
            """;

        ImmutableArray<Diagnostic> diagnostics = await CompilationHelper.RunAnalyzerAsync(
            TestContext.Current.CancellationToken,
            source);

        Diagnostic diag = Assert.Single(CompilationHelper.GetErrors(diagnostics));
        Assert.Equal(DiagnosticIds.FactKeyPassedAsFact, diag.Id);
        Assert.Contains("Retract", diag.GetMessage(), StringComparison.Ordinal);
    }

    [Fact]
    public async Task ValidUsages_ReportZeroDiagnostics()
    {
        const string source = """
            using FactsLib;

            [FactKind]
            public sealed record Pdf([FactKey] string Path);

            public sealed record UnattributedFact(int Id);

            public static class GoodUsages
            {
                public static void Run(
                    ChangeSet changes,
                    FactKind kind,
                    Pdf pdf,
                    UnattributedFact other,
                    Fact untyped,
                    Fact<Pdf> typed)
                {
                    changes.Record(pdf);
                    changes.Record(other);
                    changes.Record(untyped);
                    changes.Record(typed);
                    changes.RecordRange(new List<Pdf> { pdf });
                    changes.RecordRange(new List<Fact> { untyped });
                    changes.Rescan(new List<Pdf> { pdf });
                    changes.Rescan(kind, new List<Fact> { untyped });
                    RecordGeneric(changes, pdf);
                }

                private static void RecordGeneric<T>(ChangeSet changes, T value) where T : notnull
                {
                    changes.Record(value);
                }
            }
            """;

        ImmutableArray<Diagnostic> diagnostics = await CompilationHelper.RunAnalyzerAsync(
            TestContext.Current.CancellationToken,
            source);

        Assert.Empty(CompilationHelper.GetErrors(diagnostics));
    }

    [Fact]
    public async Task MalformedFactKinds_ReportExpectedDiagnostics()
    {
        const string source = """
            using FactsLib;

            [FactKind]
            public sealed record NoKey(string Name);

            [FactKind]
            public sealed record OptionalKey([FactKey] string? Name);

            [FactKind]
            public sealed record UnsupportedProp([FactKey] int Id, object Extra);

            [FactKind]
            public sealed record FileKey([FactKey] FileContent File);
            """;

        ImmutableArray<Diagnostic> diagnostics = await CompilationHelper.RunAnalyzerAsync(
            TestContext.Current.CancellationToken,
            source);

        string[] ids = CompilationHelper.GetErrors(diagnostics)
            .Select(static d => d.Id)
            .OrderBy(static id => id, StringComparer.Ordinal)
            .ToArray();

        Assert.Equal(
            [
                DiagnosticIds.MissingFactKey,
                DiagnosticIds.OptionalFactKey,
                DiagnosticIds.UnsupportedPropertyType,
                DiagnosticIds.FileContentFactKey,
            ],
            ids);
    }
}
