using System.Collections.Immutable;
using FactsLib.CodeGeneration.Testing;
using FactsLib.Shared;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.Text;

namespace FactsLib.Analyzers.Tests;

public sealed class ConditionAnalyzerTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Theory]
    [InlineData("page.Key.Pdf == inputs.Pdf.Path")]
    [InlineData("inputs.Pdf.Path != page.Key.Pdf && page.Key.Number == 1")]
    [InlineData("page.Key == inputs.First.Key")]
    [InlineData("page.Kind == Kind.Title && page.Number == number")]
    [InlineData("page.Note == null && null != inputs.First.Note")]
    [InlineData("page.Note == inputs.First.Note")]
    [InlineData("page.Spare == null && page.Spare == inputs.First.Spare")]
    [InlineData("page.File.Hash == inputs.First.File.Hash")]
    [InlineData("Facts.GetValue(page, tag) == Facts.GetValue(inputs.First, tag)")]
    [InlineData("Facts.GetValue(page, tag) == null")]
    [InlineData("page.Note == inputs.Maybe!.Note")]
    [InlineData("page.Obj == null && page.Obj!.Name != null")]
    [InlineData("page.Key.Pdf == inputs.First.Obj!.Name && inputs.First.Obj!.Name != null")]
    [InlineData("page.Count == inputs.First.Number")]
    [InlineData("page.Photo == null && page.Part == null")]
    [InlineData("page.Number == number && inputs.First.Photo != null && inputs.First.Part == null")]
    public Task ALookupCanUse(string condition) => AssertAccepted($"found.Where((inputs, page) => {condition});");

    [Theory]
    [InlineData("page.Key.Number > 1", "only `==` and `!=` are supported")]
    [InlineData("page.Key.Number == 1 || page.Key.Number == 2", "only `==` and `!=` are supported")]
    [InlineData("!(page.Key.Number == 1)", "only `==` and `!=` are supported")]
    [InlineData("page.IsBlank", "only `==` and `!=` are supported")]
    [InlineData("page.Text.StartsWith(\"a\")", "only `==` and `!=` are supported")]
    [InlineData("page.Text.Length == 1", "it is not a property of a fact")]
    [InlineData("page.Key.Number + 1 == number", "it is not a property of a fact")]
    [InlineData("page.Text == inputs.Pdf.Path.Trim()", "it is not a property of a fact")]
    [InlineData("page.Text == page.Note", "both sides use the same fact")]
    [InlineData("inputs.Pdf.Path == \"a\"", "it does not use the fact to find")]
    [InlineData("number == 1", "it does not use the fact to find")]
    [InlineData("page.Text == null", "it always has a value")]
    [InlineData("inputs.Pdf.Path == null && page.Key.Number == 1", "it always has a value")]
    [InlineData("page.Loose == null", "each of its properties may be null")]
    [InlineData("page.Key != inputs.First.Key", "which differ if one of them does")]
    [InlineData("page.Key == new PageKey(\"a\", 1)", "Compare each of its properties with a value")]
    [InlineData("page.File == inputs.First.File", "files are compared by their hash")]
    [InlineData("inputs.Pages.Count == 1", "it does not use the fact to find")]
    [InlineData("page.Key.Number == inputs.Pages.Count", "it uses a set. Use Match")]
    [InlineData("(short) page.Key.Number == 1", "it is converted to another type")]
    [InlineData("page.Big == inputs.First.Number", "'page.Big' has the type long, but 'inputs.First.Number' has int")]
    [InlineData("(int) page.Kind == inputs.First.Number", "has the type Kind, but")]
    [InlineData("(int) page.Kind == (int) inputs.First.Color", "has the type Kind, but")]
    [InlineData("(Color) page.Kind == Color.Blue", "it is converted to another type")]
    [InlineData("page.Scan == inputs.First.Scan", "files are compared by their hash")]
    [InlineData("page.Key.Number == 1 && inputs.First.Note == name", "with a literal `null`")]
    public Task ALookupCannotUse(string condition, string reason)
    {
        return AssertRefused($"found.Where((inputs, page) => {condition});", reason);
    }

    [Theory]
    [InlineData("other.Page == page.Key")]
    [InlineData("page.Text == other.Text && page.Key.Number != other.Page.Number")]
    [InlineData("other.Page == page.Key && page.Note != null && other.Note == null")]
    [InlineData("other.Note == page.Note")]
    [InlineData("other.Page == page.Key && page.Photo != null && page.Part == null")]
    [InlineData("Facts.GetValue(page, tag) == other.Note")]
    public Task AMatchCanUse(string condition) => AssertAccepted(NewMatch(condition));

    [Theory]
    [InlineData("other.Text == \"a\"", "Use Where to compare with a value")]
    [InlineData("other.Note == null", "it does not compare the fact to find")]
    [InlineData("other.Page == page.Key || other.Text == page.Text", "joined with `&&`")]
    [InlineData("other.Page != page.Key", "which differ if one of them does")]
    [InlineData("other.Text == page.Text.ToLower()", "it is not a property of a fact")]
    [InlineData("other.Page.Number == page.Big", "'other.Page.Number' has the type int, but 'page.Big' has long")]
    public Task AMatchCannotUse(string condition, string reason) => AssertRefused(NewMatch(condition), reason);

    [Theory]
    [InlineData("page.Key.Pdf == name && !(page.Key.Number != 1 || page.Note == null)")]
    [InlineData("page.File.Hash == hash")]
    [InlineData("Facts.GetValue(page, tag) != \"a\"")]
    [InlineData("page.Spare == null")]
    [InlineData("page.Kind != Kind.Title")]
    public Task AQueryCanUse(string condition) => AssertAccepted(NewQuery(condition));

    [Theory]
    [InlineData("page.Key.Number > 1", "joined with `&&`, `||` and `!`")]
    [InlineData("page.IsBlank", "joined with `&&`, `||` and `!`")]
    [InlineData("page.Key == key", "Compare each of its properties with a value")]
    [InlineData("page.Text == page.Note", "both sides use the same fact")]
    [InlineData("number == 1", "it does not use the fact")]
    [InlineData("page.Text.Contains(name)", "joined with `&&`, `||` and `!`")]
    [InlineData("page.Count!.Value == 1", "Compare it without `.Value`")]
    public Task AQueryCannotUse(string condition, string reason) => AssertRefused(NewQuery(condition), reason);

    [Theory]
    [InlineData("page.Key.Pdf == pdf && page.Key.Number != other.Number")]
    [InlineData("page.Note == pdf.Trim()")]
    public Task AParsedFilterCanUse(string condition) => AssertAccepted(NewParsedFilter(condition));

    [Theory]
    [InlineData("page.Key.Number > other.Number", "joined with `&&`, `||` and `!`")]
    [InlineData("pdf == other.Pdf", "it does not use the fact")]
    [InlineData("page.Key == other", "Compare each of its properties with a value")]
    public Task AParsedFilterCannotUse(string condition, string reason)
    {
        return AssertRefused(NewParsedFilter(condition), reason);
    }

    [Theory]
    [InlineData("pages.CreateFilter<string, int>((page, pdf, count) => page.Key.Pdf == pdf && page.Count == count);")]
    [InlineData("rule.CreateFilter<string>((inputs, pdf) => inputs.First.Key.Pdf == pdf);")]
    [InlineData("rule.CreateFilter(inputs => inputs.First.Key.Number != number);")]
    public Task AKindOrARuleCanCreate(string statement) => AssertAccepted(statement);

    [Theory]
    [InlineData("pages.CreateFilter<int>((page, count) => page.Count > count);", "joined with `&&`, `||` and `!`")]
    [InlineData("rule.CreateFilter<int>((inputs, count) => inputs.First.Count > count);", "joined with `&&`, `||` and `!`")]
    public Task AKindOrARuleCannotCreate(string statement, string reason) => AssertRefused(statement, reason);

    [Fact]
    public async Task ItIsReportedAtThePartThatIsNotSupported()
    {
        Diagnostic error = Assert.Single(await FindErrors(NewQuery("page.Key.Number == 1 && page.Text.Length > 3")));

        SourceText text = await error.Location.SourceTree!.GetTextAsync(Ct);
        Assert.Equal(expected: "page.Text.Length > 3", actual: text.ToString(error.Location.SourceSpan));
    }

    private static string NewMatch(string condition)
    {
        return $"others.Match(inputs => inputs.Pages, (page, other) => {condition});";
    }

    private static string NewQuery(string condition) => $"partition.QueryCurrent<Page>(page => {condition}, default);";

    private static string NewParsedFilter(string condition)
    {
        return $"Filter.Parse((Page page, string pdf, PageKey other) => {condition});";
    }

    private static async Task AssertAccepted(string statement) => Assert.Empty(await FindErrors(statement));

    private static async Task AssertRefused(string statement, string reason)
    {
        Diagnostic error = Assert.Single(await FindErrors(statement));
        Assert.Equal(expected: DiagnosticIds.UnsupportedCondition, actual: error.Id);
        Assert.Contains(expectedSubstring: reason, actualString: error.GetMessage(), StringComparison.Ordinal);
    }

    private static async Task<ImmutableArray<Diagnostic>> FindErrors(string statement)
    {
        string source = $$"""
            using FactsLib;

            [FactKind] public sealed record Pdf([FactKey] string Path);
            [FactKind] public sealed record Page(
                [FactKey] PageKey Key,
                string Text,
                string? Note,
                Kind Kind,
                int Number,
                int? Count,
                bool IsBlank,
                PageKey? Spare,
                Loose? Loose,
                FactFile File,
                Named? Obj,
                long Big,
                Color Color,
                Scan Scan,
                byte[]? Photo,
                Part? Part);
            [FactKind] public sealed record Other([FactKey] PageKey Page, string Text, string? Note);
            public readonly record struct PageKey(string Pdf, int Number);
            public readonly record struct Loose(string? Name, int? Size);
            public sealed record Named(string Name);
            public sealed class Part
            {
                public required string Name { get; init; }
            }
            public readonly record struct Scan(int Number, FactFile File);
            public enum Kind { Title, Text }
            public enum Color { Red, Blue }
            public sealed record Inputs(
                Pdf Pdf,
                Page First,
                Page? Maybe,
                FactCollection<Page> Pages,
                Page Found,
                FactCollection<Other> Others);

            public static class Use
            {
                public static void Run(
                    Partition partition,
                    LookupBuilder<Inputs, Page> found,
                    SetLookupBuilder<Inputs, Other> others,
                    OptionalPropertyId<Page, string> tag,
                    string name,
                    int number,
                    PageKey key,
                    Hash<byte[]> hash,
                    FactKind<Page> pages,
                    Rule<Inputs, Other> rule)
                {
                    {{statement}}
                }
            }
            """;

        GeneratorRunOutput generated = CompilationHelper.RunGenerator(source);
        ImmutableArray<Diagnostic> compiled = generated.OutputCompilation.GetDiagnostics(Ct);
        Assert.Empty(CompilationHelper.GetErrors(compiled));
        ImmutableArray<Diagnostic> found = await CompilationHelper.RunAnalyzerAsync(Ct, source);
        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(found);
        return errors;
    }
}
