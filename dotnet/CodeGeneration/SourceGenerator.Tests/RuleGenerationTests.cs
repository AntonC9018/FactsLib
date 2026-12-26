using System.Collections.Immutable;
using FactsLib.CodeGeneration.Testing;
using Microsoft.CodeAnalysis;

namespace FactsLib.SourceGenerator.Tests;

/// <summary>The code for the inputs and outputs of rules.</summary>
public sealed class RuleGenerationTests
{
    private const string Kinds = """
        using FactsLib;

        [FactKind] public sealed record Pdf([FactKey] string Path);
        [FactKind] public sealed record Page([FactKey] PageKey Key, string Text);
        [FactKind] public sealed record Info([FactKey] string Pdf, int PageCount);
        [FactKind] public readonly record struct Cover([FactKey] string Pdf);
        public readonly record struct PageKey(string Pdf, int Number);

        """;

    [Fact]
    public void RulesOfTheGuide_Compile()
    {
        const string source = Kinds + """
            public sealed record SplitInputs(Pdf Pdf);
            public sealed record SplitOutputs(Info Info, Page[] Pages, Page? First, Cover? Cover);
            internal sealed record ReadInputs(Page @event);

            static class Use
            {
                static void Declare(FactsBuilder facts)
                {
                    RuleBuilder<SplitInputs, SplitOutputs> split = facts.Rule<SplitInputs>()
                        .Producing<SplitOutputs>()
                        .Create("split", version: 1);
                    split.Anchor(i => i.Pdf);
                    Rule<ReadInputs, Info?> read = facts.Rule<ReadInputs>()
                        .ProducingOptional<Info>()
                        .Create("read", version: 1);
                    Rule<ReadInputs, Cover?> cover = facts.Rule<ReadInputs>()
                        .ProducingOptional<Cover>()
                        .Create("cover", version: 1);
                    RuleCode code = read.RunWith(Read, chunkSize: 10);
                }

                static Task Split(Chunk<SplitInputs, SplitOutputs> chunk, CancellationToken ct)
                {
                    foreach (var job in chunk.Jobs)
                    {
                        Accessor<Pdf> pdf = job.Inputs.Pdf;
                        string path = pdf.Path.GetValue();
                        job.Complete(new SplitOutputs(new Info(path, 0), [], First: null, Cover: null));
                    }
                    return Task.CompletedTask;
                }

                static Task Read(Chunk<ReadInputs, Info?> chunk, CancellationToken ct)
                {
                    foreach (var job in chunk.Jobs)
                    {
                        int number = job.Inputs.@event.Key.Number;
                        job.Complete(number == 1 ? new Info("x", number) : null);
                    }
                    return Task.CompletedTask;
                }
            }
            """;

        var generated = GenerateAndCompile(source);

        Assert.Contains("OutputsShape<global::SplitOutputs>.Register", generated, StringComparison.Ordinal);
        Assert.Contains("o.AddOne<global::Info>();", generated, StringComparison.Ordinal);
        Assert.Contains("o.AddMany<global::Page>();", generated, StringComparison.Ordinal);
        Assert.Contains("o.AddOptional<global::Page>();", generated, StringComparison.Ordinal);
        Assert.Contains("o.AddOptional<global::Cover>();", generated, StringComparison.Ordinal);
        Assert.Contains("public global::FactsLib.Accessor<global::Pdf> Pdf", generated, StringComparison.Ordinal);
        Assert.Contains("internal global::FactsLib.Accessor<global::Page> @event", generated, StringComparison.Ordinal);
    }

    [Fact]
    public void AnInputWithAQuestionMark_CanBeNull()
    {
        const string source = Kinds + """
            public sealed record Inputs(Page Page, Info Info, Info? Maybe, Cover Cover, Cover? MaybeCover);

            static class Use
            {
                static void Declare(FactsBuilder facts)
                {
                    var rule = facts.Rule<Inputs>().ProducingMany<Pdf>().Create("a", version: 1);
                    rule.Anchor(i => i.Page);
                    InputId<Inputs, Info> info = rule.Lookup(i => i.Info)
                        .Where((i, s) => s.Pdf == i.Page.Key.Pdf);
                    InputId<Inputs, Info> maybe = rule.Lookup(i => i.Maybe)
                        .Where((i, s) => s.Pdf == i.Info.Pdf);
                    InputId<Inputs, Cover> cover = rule.Lookup(i => i.Cover);
                    InputId<Inputs, Cover> maybeCover = rule.Lookup(i => i.MaybeCover)
                        .Where((i, c) => c.Pdf == i.Maybe!.Pdf);
                }

                static int? Read(Job<Inputs, Pdf[]> job)
                {
                    string pdf = job.Inputs.Cover.Pdf.GetValue();
                    string? maybe = job.Inputs.MaybeCover?.Pdf.GetValue();
                    return job.Inputs.Maybe?.PageCount ?? job.Inputs.Info.PageCount;
                }
            }
            """;

        var generated = GenerateAndCompile(source);

        const string registration = "InputsShape<global::Inputs>.Register("
            + "optional: [\"Maybe\", \"MaybeCover\"], required: [\"Page\", \"Info\", \"Cover\"]);";
        Assert.Contains(registration, generated, StringComparison.Ordinal);
    }

    [Fact]
    public void ASetWithoutAFactClassIsNotAFact()
    {
        const string source = Kinds + """
            public sealed record Inputs(Pdf Pdf, FactCollection Pages);

            static class Use
            {
                static void Declare(FactsBuilder facts)
                {
                    facts.Rule<Inputs>().Producing<Info>().Create("count", version: 1);
                }
            }
            """;

        var generated = GenerateAndCompile(source);

        Assert.DoesNotContain("Accessor<global::FactsLib.FactCollection>", generated, StringComparison.Ordinal);
    }

    [Fact]
    public void AnInputCanBeASetOfFacts()
    {
        const string source = Kinds + """
            public sealed record Inputs(Pdf Pdf, FactCollection<Page> Pages, FactCollection<Cover> Covers);

            static class Use
            {
                static void Declare(FactsBuilder facts)
                {
                    var rule = facts.Rule<Inputs>().Producing<Info>().Create("count", version: 1);
                    rule.Anchor(inputs => inputs.Pdf);
                    InputSetId<Inputs, Page> pages = rule.LookupSet(inputs => inputs.Pages)
                        .Where((inputs, page) => page.Key.Pdf == inputs.Pdf.Path)
                        .BlockedIfEmpty();
                    InputSetId<Inputs, Cover> covers = rule.LookupSet(inputs => inputs.Covers)
                        .Match(
                            set: inputs => inputs.Pages,
                            condition: (page, cover) => cover.Pdf == page.Key.Pdf,
                            match: match => match.BlockedIfUnmatched());
                }

                static int Read(Job<Inputs, Info> job)
                {
                    int sum = job.Inputs.Covers.Count;
                    foreach (var page in job.Inputs.Pages.SortedBy(page => page.Key.Number))
                    {
                        sum += page.Key.Number;
                    }
                    return sum;
                }
            }
            """;

        var generated = GenerateAndCompile(source);

        const string pages = "public global::FactsLib.FactCollection<global::Page> Pages";
        Assert.Contains(pages, generated, StringComparison.Ordinal);
        const string covers = "public global::FactsLib.FactCollection<global::Cover> Covers";
        Assert.Contains(covers, generated, StringComparison.Ordinal);
        // A set is never null.
        const string registration = "Register(optional: [], required: [\"Pdf\"]);";
        Assert.Contains(registration, generated, StringComparison.Ordinal);
    }

    [Fact]
    public void WithoutNullableTypes_TheGeneratorSaysNothing()
    {
        const string source = Kinds + """
            #nullable disable
            public sealed record Inputs(Page Page, Info Info, Cover Cover);
            #nullable restore

            static class Use
            {
                static void Declare(FactsBuilder facts) => facts.Rule<Inputs>();

                static Accessor<Info> Read(Job<Inputs, Pdf> job) => job.Inputs.Info;
            }
            """;

        var generated = GenerateAndCompile(source);

        Assert.Contains("Register(optional: [], required: [\"Cover\"]);", generated, StringComparison.Ordinal);
    }

    [Fact]
    public void InputsOfTwoRules_AreGeneratedOnce()
    {
        const string source = Kinds + """
            public sealed record Inputs(Pdf Pdf);

            static class Use
            {
                static void Declare(FactsBuilder facts)
                {
                    facts.Rule<Inputs>().Producing<Info>().Create("a", version: 1);
                    facts.Rule<Inputs>().ProducingMany<Page>().Create("b", version: 1);
                }
            }
            """;

        var generated = GenerateAndCompile(source);

        const string extension = "extension(global::FactsLib.Inputs<global::Inputs> i)";
        int first = generated.IndexOf(extension, StringComparison.Ordinal);
        int last = generated.LastIndexOf(extension, StringComparison.Ordinal);
        Assert.NotEqual(expected: -1, actual: first);
        Assert.Equal(expected: first, actual: last);
        // A fact kind is an output by itself, so it needs no code for a type of outputs.
        Assert.DoesNotContain(expectedSubstring: "OutputsShape", actualString: generated, StringComparison.Ordinal);
    }

    [Theory]
    [InlineData("public sealed record Outputs(Info Info, int Count);")]
    [InlineData("public sealed record Outputs(Page?[] Pages);")]
    [InlineData("public sealed record Outputs(Page[]? Pages);")]
    [InlineData("public sealed record Outputs;")]
    public void OutputsThatAreNotFacts_GetNoCode(string outputs)
    {
        var source = $$"""
            {{Kinds}}
            {{outputs}}
            public sealed record Inputs(Pdf Pdf);

            static class Use
            {
                static void Declare(FactsBuilder facts) => facts.Rule<Inputs>().Producing<Outputs>();
            }
            """;

        var generated = GenerateAndCompile(source);

        Assert.DoesNotContain(expectedSubstring: "OutputsShape", actualString: generated, StringComparison.Ordinal);
    }

    /// <summary>Returns the generated code, which must compile without errors.</summary>
    private static string GenerateAndCompile(string source)
    {
        GeneratorRunOutput run = CompilationHelper.RunGenerator(source);
        Assert.Empty(run.GeneratorDiagnostics);
        ImmutableArray<Diagnostic> diagnostics = run.OutputCompilation.GetDiagnostics(TestContext.Current.CancellationToken);
        Assert.Empty(CompilationHelper.GetErrors(diagnostics));
        Assert.NotNull(run.GeneratedSource);
        return run.GeneratedSource;
    }
}
