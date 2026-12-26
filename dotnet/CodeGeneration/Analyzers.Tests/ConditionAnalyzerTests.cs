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
    [InlineData("page.Spare == default && page.Count == default(int?)")]
    [InlineData("page.Number == number && inputs.First.Count == default")]
    [InlineData("(object?) page.Note == null && (object?) page.Spare != null")]
    [InlineData("(LongKind) page.Number == LongKind.Second && (short) page.ByteKind == 1")]
    [InlineData("Facts.GetValue(page, size)!.Value == 1")]
    [InlineData("page.Inherited == \"a\" && page.Obj!.Inherited == 1")]
    [InlineData("page.Hidden == null")]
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
    [InlineData("page.Number == default(int?)", "it always has a value")]
    [InlineData("page.Part == inputs.First.Part", "C# compares Part by reference")]
    [InlineData("page.Photo == inputs.First.Photo", "C# compares arrays by reference")]
    [InlineData("page.Photo == bytes", "C# compares arrays by reference")]
    [InlineData("page.Bytes == inputs.First.Bytes", "C# compares arrays by reference")]
    [InlineData("Facts.GetValue(page.Copy!, tag) == name", "it is not a property of a fact")]
    [InlineData("Facts.GetValue(inputs.First.Copy!, tag) == page.Note", "it is not a property of a fact")]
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
    [InlineData("other.Page == page.Key && page.Spare == default && other.Note == default")]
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
    [InlineData("page.Key.Pdf == name && !(page.Key.Number == 1)")]
    [InlineData("Facts.GetValue(page, tag) == name")]
    public Task AQueryOfCollisionsCanUse(string condition) => AssertAccepted(NewCollisionQuery(condition));

    [Theory]
    [InlineData("page.Text == name")]
    [InlineData("page.Key.Number == 1 && page.Spare!.Value.Number == 1", "Compare it without `.Value`")]
    [InlineData("page.Obj!.Name == name")]
    [InlineData("page.File.Hash == hash")]
    public Task AQueryOfCollisionsCannotUse(string condition, string reason = "can only use the key")
    {
        return AssertRefused(NewCollisionQuery(condition), reason);
    }

    [Theory]
    [InlineData("found.Where(() => true);")]
    [InlineData("found.Where(page => page.Number == 1);")]
    [InlineData("others.Match(inputs => inputs.Pages, () => true);")]
    [InlineData("others.Match(inputs => inputs.Pages, page => page.Number == 1);")]
    [InlineData("partition.QueryCurrent<Page>(() => true, default);")]
    [InlineData("partition.QueryCurrent<Page>((page, other) => page.Number == 1, default);")]
    public async Task OnlyTheCompilerReportsALambdaWithOtherParameters(string statement)
    {
        Assert.Empty(await RunAnalyzer(NewSource(statement)));
    }

    [Fact]
    public async Task TypesThatGeneratedCodeCannotNameCanBeUsed()
    {
        const string source = """
            using FactsLib;

            public interface IInputs { Word First { get; } }
            public sealed record Open<T>(T First, FactCollection<T> All) where T : class;
            public abstract class Named { public string Name { get; init; } = ""; }
            public class Numbered { protected Numbered() { } public int Number { get; init; } }
            public sealed class Word : Named { public int Id { get; init; } }
            public sealed class Line : Numbered { public Line() { } }
            public sealed class OnlyParameter(string? name) { public string Name { get; } = name!; }
            public sealed class Priced { public decimal Price { get; init; } }
            public interface IHasText { string? Text { get; } }

            public static class Use
            {
                private sealed record Inputs(Secret First, Word Word) { public Line Line => throw new Exception(); }
                private sealed record Secret(string Text, SecretKey Key);
                private readonly record struct SecretKey(int Number);
                private sealed class FieldInputs { public Word First = null!; }

                private static void Run(
                    LookupBuilder<Inputs, Secret> secrets,
                    LookupBuilder<Inputs, Word> words,
                    LookupBuilder<IInputs, Word> ofInterface,
                    LookupBuilder<FieldInputs, Word> ofField,
                    LookupBuilder<Inputs, OnlyParameter> optional)
                {
                    secrets.Where((inputs, secret) => secret.Text == inputs.First.Text && secret.Key.Number == 1);
                    secrets.Where((inputs, secret) => secret.Key == inputs.First.Key);
                    words.Where((inputs, word) => word.Name == inputs.Word.Name && word.Id == inputs.Line.Number);
                    ofInterface.Where((inputs, word) => word.Id == inputs.First.Id);
                    ofField.Where((inputs, word) => word.Id == inputs.First.Id);
                    optional.Where((inputs, found) => found.Name == null);
                }

                public static void RunOpen<T>(LookupBuilder<Open<T>, Word> words, LookupBuilder<Open<Word>, T> any)
                    where T : class, IHasText
                {
                    words.Where((inputs, word) => word.Name == inputs.First.Text);
                    any.Where((inputs, found) => found.Text == null);
                }

                public static void RunPriced(LookupBuilder<IInputs, Priced> priced)
                {
                    priced.Where((inputs, found) => found.Price == 1m);
                }
            }
            """;

        var diagnostics = CompilationHelper.CreateCompilation(source)
            .GetDiagnostics(Ct);
        Assert.Empty(CompilationHelper.GetErrors(diagnostics));
        Diagnostic error = Assert.Single(await RunAnalyzer(source));
        Assert.Contains("no property can have the type decimal", error.GetMessage(), StringComparison.Ordinal);
    }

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

    private static string NewCollisionQuery(string condition)
    {
        return $"partition.QueryCollisions<Page>(page => {condition}, default);";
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
        string source = NewSource(statement);
        GeneratorRunOutput generated = CompilationHelper.RunGenerator(source);
        ImmutableArray<Diagnostic> compiled = generated.OutputCompilation.GetDiagnostics(Ct);
        Assert.Empty(CompilationHelper.GetErrors(compiled));
        ImmutableArray<Diagnostic> errors = await RunAnalyzer(source);
        return errors;
    }

    private static async Task<ImmutableArray<Diagnostic>> RunAnalyzer(string source)
    {
        ImmutableArray<Diagnostic> found = await CompilationHelper.RunAnalyzerAsync(Ct, source);
        ImmutableArray<Diagnostic> errors = CompilationHelper.GetErrors(found);
        return errors;
    }

    private static string NewSource(string statement)
    {
        return $$"""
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
                FileContent File,
                Named? Obj,
                long Big,
                Color Color,
                Scan Scan,
                byte[]? Photo,
                Part? Part,
                ByteKind ByteKind,
                WithBytes Bytes) : PageBase
            {
                public new string? Hidden { get; init; }
                // Not saved, since it is computed.
                public Page? Copy => null;
            }
            public abstract record PageBase
            {
                public string? Inherited { get; init; }
                public int Hidden { get; init; }
            }
            [FactKind] public sealed record Other([FactKey] PageKey Page, string Text, string? Note);
            public readonly record struct PageKey(string Pdf, int Number);
            public readonly record struct Loose(string? Name, int? Size);
            public abstract record NamedBase { public int Inherited { get; init; } }
            public sealed record Named(string Name) : NamedBase;
            public readonly record struct WithBytes(int Number, byte[] Data);
            public enum ByteKind : byte { First, Second }
            public enum LongKind : long { First, Second }
            public sealed class Part
            {
                public required string Name { get; init; }
            }
            public readonly record struct Scan(int Number, FileContent File);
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
                    OptionalPropertyId<Page, int> size,
                    byte[] bytes,
                    string name,
                    int number,
                    PageKey key,
                    Hash<byte[]> hash)
                {
                    {{statement}}
                }
            }
            """;
    }
}
