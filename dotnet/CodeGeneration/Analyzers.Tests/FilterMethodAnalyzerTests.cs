using System.Collections.Immutable;
using FactsLib.CodeGeneration.Testing;
using FactsLib.Shared;
using Microsoft.CodeAnalysis;

namespace FactsLib.Analyzers.Tests;

/// <summary>What a method with the attribute Filter can be.</summary>
public sealed class FilterMethodAnalyzerTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Theory]
    [InlineData("static bool Is(Page page, int number) => page.Number == number;")]
    [InlineData("static bool Is(Page page, int number) { return page.Number != number || page.Note == null; }")]
    [InlineData("static bool Is(Page page, Page other) => page.File.Hash == other.File.Hash && page.Text == other.Text;")]
    [InlineData("static bool Is(Page page, string? note) => page.Note == note;")]
    [InlineData("static bool Is(Page page) => page.Text == string.Empty && page.Kind == Kind.Title;")]
    public async Task AFilterCanBe(string method) => Assert.Empty(await FindErrors(method));

    [Theory]
    [InlineData("bool Is(Page page) => page.Number == 1;", "it must be static")]
    [InlineData("static int Is(Page page) => page.Number;", "it must return bool")]
    [InlineData("static bool Is<T>(Page page) => page.Number == 1;", "can be generic")]
    [InlineData("static bool Is() => true;", "its first parameter must be a fact")]
    [InlineData("static bool Is(string page) => page == \"a\";", "its first parameter must be a fact")]
    [InlineData("static bool Is(Page page, in int number) => page.Number == number;", "cannot be `ref`, `in`, `out` or `params`")]
    [InlineData("static bool Is(Page page) { int number = 1; return page.Number == number; }", "it must only return a condition")]
    public Task AMethodCannotBeAFilter(string method, string reason)
    {
        return AssertRefused(method, id: DiagnosticIds.InvalidFilterMethod, reason);
    }

    [Theory]
    [InlineData("page.Number > number", "only `==` and `!=` are supported")]
    [InlineData("page.Text.StartsWith(text)", "only `==` and `!=` are supported")]
    [InlineData("page.Number == number + 1", "Pass what is computed as a parameter")]
    [InlineData("page.Text == text.Trim()", "Pass what is computed as a parameter")]
    [InlineData("page.Text == note", "it may be null, but the property never is")]
    [InlineData("(int) page.Kind == number", "compare the property with a value of its type, Kind")]
    [InlineData("page.Text == page.Note", "both sides use the same fact")]
    [InlineData("Facts.GetValue(page, Tags.Tag) == text", "it is not a property of the fact")]
    public Task AFilterCannotUse(string condition, string reason)
    {
        string method = $"static bool Is(Page page, int number, string text, string? note) => {condition};";
        return AssertRefused(method, id: DiagnosticIds.UnsupportedCondition, reason);
    }

    [Fact]
    public async Task AFilterCannotBeInARecordStruct()
    {
        const string method = """
            static bool Is(Page page) => page.Number == 1;

                public partial record struct Inner
                {
                    [Filter]
                    public static bool Has(Page page) => page.Number == 1;
                }
            """;
        await AssertRefused(method: method, id: DiagnosticIds.InvalidFilterMethod, reason: "it cannot be in a record struct");
    }

    private static async Task AssertRefused(string method, string id, string reason)
    {
        Diagnostic error = Assert.Single(await FindErrors(method));
        Assert.Equal(expected: id, actual: error.Id);
        Assert.Contains(expectedSubstring: reason, actualString: error.GetMessage(), StringComparison.Ordinal);
    }

    private static async Task<ImmutableArray<Diagnostic>> FindErrors(string method)
    {
        string source = $$"""
            using FactsLib;

            [FactKind] public sealed record Page([FactKey] int Number, string Text, string? Note, Kind Kind, FactFile File);
            public enum Kind { Title, Text }
            public static class Tags
            {
                public static OptionalPropertyId<Page, string> Tag;
            }

            public partial class Filters
            {
                [Filter]
                public {{method}}
            }
            """;

        GeneratorRunOutput generated = CompilationHelper.RunGenerator(source);
        ImmutableArray<Diagnostic> compiled = generated.OutputCompilation.GetDiagnostics(Ct);
        Assert.Empty(CompilationHelper.GetErrors(compiled));
        ImmutableArray<Diagnostic> found = await CompilationHelper.RunAnalyzerAsync(Ct, source);
        return CompilationHelper.GetErrors(found);
    }
}
