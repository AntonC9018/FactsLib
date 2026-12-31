using System.Collections.Immutable;
using FactsLib.CodeGeneration.Testing;
using Microsoft.CodeAnalysis;

namespace FactsLib.SourceGenerator.Tests;

/// <summary>The overloads that return filters.</summary>
public sealed class FilterGenerationTests
{
    private const string Kinds = """
        using FactsLib;

        namespace App;

        public enum Kind { Title, Text }
        public readonly record struct PageKey(string Pdf, int Number);
        public sealed class Search
        {
            public string? Text { get; init; }
            public required PageKey Key { get; init; }
        }
        [FactKind] public sealed record Page([FactKey] PageKey Key, string Text, string? Note, Kind Kind, long Big);

        """;

    [Fact]
    public void AFilterIsWrittenInTheOrderOfItsConditions()
    {
        const string source = Kinds + """
            public static partial class Filters
            {
                [Filter]
                internal static bool Matches(Page page, string pdf, Kind @event) =>
                    page.Key.Pdf == pdf && !(page.Kind != @event || page.Note == null);
            }
            """;

        string filter = Assert.Single(Compile(source));

        const string expectedOverload = """
            internal static global::FactsLib.Filter<global::App.Page, (string, global::App.Kind)> Matches(string pdf, global::App.Kind @event)
            """;
        const string expectedSteps = """
                        target.EqualTo("Key.Pdf", values.Item1);
                        target.EqualTo("Kind", values.Item2);
                        target.Not();
                        target.IsMissing("Note");
                        target.Or();
                        target.Not();
                        target.And();
            """;
        Assert.Contains(expectedSubstring: expectedOverload, actualString: filter, StringComparison.Ordinal);
        Assert.Contains(expectedSubstring: expectedSteps, actualString: filter, StringComparison.Ordinal);
        Assert.Contains("UsesOnlyKey => false", filter, StringComparison.Ordinal);
    }

    [Fact]
    public void AFilterOfTheKeyNeedsOnlyTheKey()
    {
        const string source = Kinds + """
            public static partial class Filters
            {
                [Filter]
                public static bool OfPdf(Page page, string pdf) => page.Key.Pdf == pdf;
            }
            """;

        string filter = Assert.Single(Compile(source));

        Assert.Contains("UsesOnlyKey => true", filter, StringComparison.Ordinal);
    }

    [Fact]
    public void FiltersCompileWhereverTheyAre()
    {
        const string source = Kinds + """
            public partial class Outer
            {
                private const int FirstNumber = 1;
                private static string Prefix => "a";

                private partial record Inner(int Number)
                {
                    [Filter]
                    private static bool IsFirst(Page page) => page.Key.Number == FirstNumber;

                    [Filter]
                    private static bool HasPrefix(Page page) => page.Text == Prefix;

                    public static Filter<Page, int> Use() => IsFirst();
                }

                [Filter]
                protected internal static bool Found(Page page, Search search, long big = 5, string? note = "a\"b") =>
                    page.Key.Pdf == search.Key.Pdf && page.Note == search.Text && page.Big == big && note == page.Note;

                [Filter]
                public static bool OfNumber(Page page, int number) => page.Key.Number == number && page.Big == number;

                [Filter]
                public static bool OfNumber(Page page, long number) { return page.Big == number; }

                [Filter]
                public static bool IsKind(Page page, Kind kind = Kind.Text) => page.Kind == kind;

                public static object Use(Search search) => Found(search).Equals(OfNumber(1)) && IsKind().Equals(OfNumber(1L));
            }
            """;

        ImmutableArray<string> filters = Compile(source);

        Assert.Equal(expected: 6, actual: filters.Length);
    }

    [Fact]
    public void AMethodThatCannotBeAFilterGetsNoOverload()
    {
        const string source = Kinds + """
            public static partial class Filters
            {
                [Filter]
                public static bool Above(Page page, int number) => page.Key.Number > number;
            }
            """;

        Assert.Empty(Compile(source));
    }

    private static ImmutableArray<string> Compile(string source)
    {
        GeneratorRunOutput result = CompilationHelper.RunGenerator(treatWarningsAsErrors: true, source);
        ImmutableArray<Diagnostic> diagnostics = result.OutputCompilation.GetDiagnostics(TestContext.Current.CancellationToken);
        Assert.Empty(CompilationHelper.GetErrors(diagnostics));
        Assert.Empty(result.GeneratorDiagnostics);
        return result.GeneratedFilters;
    }
}
