using System.Collections.Immutable;
using FactsLib.CodeGeneration.Testing;
using FactsLib.Shared;
using Microsoft.CodeAnalysis;

namespace FactsLib.Analyzers.Tests;

public sealed class FactsUsageAnalyzerTests
{
    public static TheoryData<string, string, string, string> AnalyzerCases
    {
        get
        {
            return new()
            {
                {
                    "Rescan of untyped facts without a kind",
                    "changes.Rescan(new List<Fact>());",
                    DiagnosticIds.UntypedFactWithoutKind,
                    "Rescan(kind, facts)"
                },
                {
                    "Recording something that is not a fact",
                    "changes.Record(\"oops\");",
                    DiagnosticIds.NotAFactKind,
                    "string"
                },
                {
                    "Recording an accessor",
                    "changes.Record(pdfAccessor);",
                    DiagnosticIds.AccessorPassedAsFact,
                    "GetValue()"
                },
                {
                    "List recorded as one fact",
                    "changes.Record(new List<Pdf>());",
                    DiagnosticIds.CollectionPassedToRecord,
                    "RecordRange"
                },
            };
        }
    }

    [Theory]
    [MemberData(nameof(AnalyzerCases))]
    public async Task AnalyzerCase_CompilesWithoutAnalyzerAndReportsErrorWithAnalyzer(
        string description,
        string statement,
        string expectedDiagnosticId,
        string expectedMessageSubstring)
    {
        string source = $$"""
            using FactsLib;

            [FactKind]
            public sealed record Pdf([FactKey] string Path);

            public static class BadUsages
            {
                public static void Run(ChangeSet changes, Accessor<Pdf> pdfAccessor)
                {
                    {{statement}}
                }
            }
            """;

        CancellationToken ct = TestContext.Current.CancellationToken;

        // First verify the case compiles cleanly in C# without the analyzer.
        GeneratorRunOutput genRun = CompilationHelper.RunGenerator(source);
        Assert.Empty(genRun.GeneratorDiagnostics);
        ImmutableArray<Diagnostic> compileErrors = CompilationHelper.GetErrors(
            genRun.OutputCompilation.GetDiagnostics(ct));
        Assert.True(
            compileErrors.IsEmpty,
            $"Expected case '{description}' to compile cleanly without analyzer, but got:\n{string.Join("\n", compileErrors)}");

        // Then verify the analyzer refuses it with the expected error diagnostic and message.
        ImmutableArray<Diagnostic> analyzerDiags = await CompilationHelper.RunAnalyzerAsync(ct, source);
        Diagnostic diag = Assert.Single(CompilationHelper.GetErrors(analyzerDiags));
        Assert.Equal(expectedDiagnosticId, diag.Id);
        Assert.Contains(expectedMessageSubstring, diag.GetMessage(), StringComparison.Ordinal);
    }

    [Fact]
    public async Task NestedCollectionsInRecordRangeAndRescan_ReportFL0005()
    {
        const string source = """
            using FactsLib;

            [FactKind]
            public sealed record Pdf([FactKey] string Path);

            public static class BadCollections
            {
                public static void Run(ChangeSet changes)
                {
                    changes.RecordRange(new List<List<Pdf>>());
                    changes.Rescan(new List<List<Pdf>>());
                    changes.RecordRange(new List<Pdf[]>());
                }
            }
            """;

        ImmutableArray<Diagnostic> diagnostics = await CompilationHelper.RunAnalyzerAsync(
            TestContext.Current.CancellationToken,
            source);

        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(diagnostics);
        Assert.Equal(3, errors.Length);
        Assert.All(errors, static d => Assert.Equal(DiagnosticIds.NotAFactKind, d.Id));
    }

    [Fact]
    public async Task NullableNonFactTypes_ReportFL0005()
    {
        const string source = """
            using FactsLib;

            public static class BadNullables
            {
                public static void Run(ChangeSet changes, string? maybeText, int? maybeInt, Guid? maybeGuid)
                {
                    changes.Record(maybeText);
                    changes.Record(maybeInt);
                    changes.Record(maybeGuid);
                }
            }
            """;

        ImmutableArray<Diagnostic> diagnostics = await CompilationHelper.RunAnalyzerAsync(
            TestContext.Current.CancellationToken,
            source);

        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(diagnostics);
        Assert.Equal(3, errors.Length);
        Assert.All(errors, static d => Assert.Equal(DiagnosticIds.NotAFactKind, d.Id));
    }

    [Fact]
    public async Task DeclarationsPassedToRecord_ReportFL0005()
    {
        const string source = """
            using FactsLib;

            [FactKind]
            public sealed record Pdf([FactKey] string Path);

            public static class BadDeclarations
            {
                public static void Run(FactsBuilder facts, ChangeSet changes, FactKind<Pdf> kind)
                {
                    changes.Record(kind);
                    changes.Record(facts.Kind<Pdf>());
                    changes.Record(facts.AddKind("Page"));
                    changes.Record(facts.AddPartitionKey());
                }
            }
            """;

        ImmutableArray<Diagnostic> diagnostics = await CompilationHelper.RunAnalyzerAsync(
            TestContext.Current.CancellationToken,
            source);

        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(diagnostics);
        Assert.Equal(4, errors.Length);
        Assert.All(errors, static d => Assert.Equal(DiagnosticIds.NotAFactKind, d.Id));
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

    [Fact]
    public async Task GrowingGenericNestedType_ReportsUnsupportedPropertyType()
    {
        const string source = """
            using FactsLib;

            public sealed record Grow<T>(Grow<Grow<T>>? Next);

            [FactKind]
            public sealed record Root([FactKey] int Id, Grow<int>? Start);
            """;

        ImmutableArray<Diagnostic> diagnostics = await CompilationHelper.RunAnalyzerAsync(
            TestContext.Current.CancellationToken,
            source);

        Diagnostic diag = Assert.Single(
            CompilationHelper.GetErrors(diagnostics),
            static d => d.Id == DiagnosticIds.UnsupportedPropertyType);
        Assert.Contains(
            expectedSubstring: "Next",
            actualString: diag.GetMessage(),
            comparisonType: StringComparison.Ordinal);
    }

    [Fact]
    public async Task InvalidFactKindDeclarations_ReportFL0010AndEmitNoCode()
    {
        const string source = """
            using FactsLib;

            [FactKind]
            public sealed record Wrapper<T>([FactKey] int Id, T Value);

            public sealed class Outer<T>
            {
                [FactKind]
                public sealed record Inner([FactKey] int Id);
            }

            [FactKind]
            public abstract record AbstractFact([FactKey] int Id);

            [FactKind]
            public static class StaticFact
            {
            }

            public sealed class Container
            {
                [FactKind]
                private sealed record PrivateFact([FactKey] int Id);

                [FactKind]
                protected sealed record ProtectedFact([FactKey] int Id);
            }
            """;

        CancellationToken ct = TestContext.Current.CancellationToken;
        GeneratorRunOutput genRun = CompilationHelper.RunGenerator(source);
        Assert.Empty(genRun.GeneratorDiagnostics);
        Assert.Null(genRun.GeneratedSource);

        ImmutableArray<Diagnostic> compileErrors = CompilationHelper.GetErrors(
            genRun.OutputCompilation.GetDiagnostics(ct));
        Assert.Empty(compileErrors);

        ImmutableArray<Diagnostic> diagnostics = await CompilationHelper.RunAnalyzerAsync(ct, source);
        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(diagnostics);
        Assert.Equal(6, errors.Length);
        Assert.All(errors, static d => Assert.Equal(DiagnosticIds.InvalidFactKind, d.Id));
    }

    [Fact]
    public async Task InaccessibleNestedComposite_ReportsUnsupportedPropertyTypeAndEmitsNoCode()
    {
        const string source = """
            using FactsLib;

            public sealed class Holder
            {
                private readonly record struct Hidden(int Value);

                [FactKind]
                public sealed record FactWithHidden([FactKey] int Id, Hidden Detail);
            }
            """;

        CancellationToken ct = TestContext.Current.CancellationToken;
        GeneratorRunOutput genRun = CompilationHelper.RunGenerator(source);
        Assert.Empty(genRun.GeneratorDiagnostics);
        Assert.Null(genRun.GeneratedSource);

        ImmutableArray<Diagnostic> diagnostics = await CompilationHelper.RunAnalyzerAsync(ct, source);
        Diagnostic diag = Assert.Single(
            CompilationHelper.GetErrors(diagnostics),
            static d => d.Id == DiagnosticIds.UnsupportedPropertyType);
        Assert.Contains(
            expectedSubstring: "Detail",
            actualString: diag.GetMessage(),
            comparisonType: StringComparison.Ordinal);
    }

    [Fact]
    public async Task NoAccessibleConstructor_ReportsFL0011AndEmitsNoCode()
    {
        const string source = """
            using FactsLib;

            [FactKind]
            public sealed class UnmatchedCtorOnly
            {
                [FactKey]
                public int Id { get; init; }

                public UnmatchedCtorOnly(string unrelated)
                {
                    _ = unrelated;
                }
            }

            [FactKind]
            public sealed class PrivateParameterlessCtorOnly
            {
                [FactKey]
                public int Id { get; init; }

                private PrivateParameterlessCtorOnly()
                {
                }
            }

            public sealed class NestedNoCtor
            {
                public int Value { get; init; }

                private NestedNoCtor()
                {
                }
            }

            [FactKind]
            public sealed class WithInvalidNested
            {
                [FactKey]
                public int Id { get; init; }

                public required NestedNoCtor Detail { get; init; }
            }

            [FactKind]
            public sealed class AmbiguousCtorOnly
            {
                [FactKey]
                public int Id { get; init; }
                public int ID { get; init; }

                public AmbiguousCtorOnly(int id)
                {
                    Id = id;
                }
            }
            """;

        CancellationToken ct = TestContext.Current.CancellationToken;
        GeneratorRunOutput genRun = CompilationHelper.RunGenerator(source);
        Assert.Empty(genRun.GeneratorDiagnostics);
        Assert.Null(genRun.GeneratedSource);

        ImmutableArray<Diagnostic> diagnostics = await CompilationHelper.RunAnalyzerAsync(ct, source);
        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(diagnostics);
        Assert.Equal(expected: 4, actual: errors.Length);
        Assert.All(errors, static d => Assert.Equal(expected: DiagnosticIds.NoAccessibleConstructor, actual: d.Id));
    }

    [Fact]
    public async Task FileLocalAndRefStructFactKinds_ReportFL0010AndEmitNoCode()
    {
        const string source = """
            using FactsLib;

            [FactKind]
            file sealed record FileLocalFact([FactKey] int Id);

            [FactKind]
            public ref struct RefStructFact
            {
                [FactKey]
                public int Id { get; init; }
            }
            """;

        CancellationToken ct = TestContext.Current.CancellationToken;
        GeneratorRunOutput genRun = CompilationHelper.RunGenerator(source);
        Assert.Empty(genRun.GeneratorDiagnostics);
        Assert.Null(genRun.GeneratedSource);

        ImmutableArray<Diagnostic> diagnostics = await CompilationHelper.RunAnalyzerAsync(ct, source);
        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(diagnostics);
        Assert.Equal(expected: 2, actual: errors.Length);
        Assert.All(errors, static d => Assert.Equal(expected: DiagnosticIds.InvalidFactKind, actual: d.Id));
    }

    [Fact]
    public async Task InaccessibleFileLocalAndGenericArgMembers_ReportFL0008AndEmitNoCode()
    {
        const string source = """
            using FactsLib;

            file enum FileEnum
            {
                A = 1,
            }

            file readonly record struct FileNested(int Value);

            public readonly record struct Wrapper<T>(T Value);

            public sealed class Holder
            {
                private enum PrivateEnum
                {
                    A = 1,
                }

                private readonly record struct PrivateItem(int Value);

                [FactKind]
                public sealed class FactWithBadMembers
                {
                    [FactKey]
                    public int Id { get; init; }

                    internal FileEnum FileEnumProp { get; init; }
                    internal FileNested FileNestedProp { get; init; }
                    private PrivateEnum PrivateEnumProp { get; init; }
                    internal PrivateEnum InternalPrivateEnumProp { get; init; }
                    internal Wrapper<PrivateItem> PrivateArgProp { get; init; }
                    internal Wrapper<FileNested> FileArgProp { get; init; }
                }
            }
            """;

        CancellationToken ct = TestContext.Current.CancellationToken;
        GeneratorRunOutput genRun = CompilationHelper.RunGenerator(source);
        Assert.Empty(genRun.GeneratorDiagnostics);
        Assert.Null(genRun.GeneratedSource);

        ImmutableArray<Diagnostic> diagnostics = await CompilationHelper.RunAnalyzerAsync(ct, source);
        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(diagnostics);
        Assert.Equal(expected: 5, actual: errors.Length);
        Assert.All(errors, static d => Assert.Equal(expected: DiagnosticIds.UnsupportedPropertyType, actual: d.Id));
    }

    [Fact]
    public async Task StructPrivateDefaultCtorAndMissingRequiredMembers_ReportFL0011AndEmitNoCode()
    {
        const string source = """
            using FactsLib;

            [FactKind]
            public struct StructWithPrivateDefault
            {
                [FactKey]
                public int Id { get; init; }

                private StructWithPrivateDefault()
                {
                    Id = 0;
                }
            }

            [FactKind]
            public sealed class ObjectInitUnreadableRequired
            {
                [FactKey]
                public int Id { get; init; }

                public required string Secret { private get; init; }
            }

            [FactKind]
            public sealed class CtorWithoutSetsRequiredUnreadable
            {
                [FactKey]
                public int Id { get; init; }

                public required string Secret { private get; init; }

                public CtorWithoutSetsRequiredUnreadable(int id)
                {
                    Id = id;
                }
            }
            """;

        CancellationToken ct = TestContext.Current.CancellationToken;
        GeneratorRunOutput genRun = CompilationHelper.RunGenerator(source);
        Assert.Empty(genRun.GeneratorDiagnostics);
        Assert.Null(genRun.GeneratedSource);

        ImmutableArray<Diagnostic> diagnostics = await CompilationHelper.RunAnalyzerAsync(ct, source);
        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(diagnostics);
        Assert.Equal(expected: 3, actual: errors.Length);
        Assert.All(errors, static d => Assert.Equal(expected: DiagnosticIds.NoAccessibleConstructor, actual: d.Id));
    }
}
