using System.Collections.Immutable;
using FactsLib.CodeGeneration.Testing;
using FactsLib.Shared;
using Microsoft.CodeAnalysis;

namespace FactsLib.Analyzers.Tests;

public sealed class UndisposedResultAnalyzerTests
{
    [Theory]
    [InlineData("await foreach (var page in year.QueryAllCurrent<Page>(ct)) { }")]
    [InlineData("await foreach (var page in year.QueryAllCurrent<Page>(ct).WithCancellation(ct)) { }")]
    [InlineData("await foreach (var page in year.QueryAllCurrent<Page>(ct).WithCancellation(ct).ConfigureAwait(false)) { }")]
    [InlineData("await foreach (var page in await Find(year, ct)) { }")]
    [InlineData("await foreach (var page in await Find(year, ct).ConfigureAwait(false)) { }")]
    [InlineData("year.QueryAllCurrent<Page>(ct);")]
    [InlineData("_ = year.QueryAllCurrent<Page>(ct);")]
    [InlineData("var count = await year.QueryAllCurrent<Page>(ct).CountAsync(ct);")]
    [InlineData("var count = await System.Linq.AsyncEnumerable.CountAsync(year.QueryAllCurrent<Page>(ct), ct);")]
    [InlineData("await using var rows = year.QueryAllCurrent<Page>(ct).GetAsyncEnumerator(ct);")]
    [InlineData("IAsyncEnumerable<Accessor<Page>> pages = year.QueryAllCurrent<Page>(ct);")]
    [InlineData("var pages = year.QueryAllCurrent<Page>(ct); var count = await pages.CountAsync(ct);")]
    [InlineData("QueryResult<Accessor<Page>> pages; pages = year.QueryAllCurrent<Page>(ct);")]
    [InlineData("var pages = year.QueryAllCurrent<Page>(ct); if (pages != null) { }")]
    [InlineData("var pages = year.QueryAllCurrent<Page>(ct); if (pages is null) { return; }")]
    [InlineData("var pages = year.QueryAllCurrent<Page>(ct); if (pages is not null) { }")]
    [InlineData("var pages = ct.CanBeCanceled switch { true => year.QueryAllCurrent<Page>(ct), false => null };")]
    [InlineData("QueryResult<Accessor<Page>>? pages = null; pages ??= year.QueryAllCurrent<Page>(ct);")]
    [InlineData("var pages = year.QueryAllCurrent<Page>(ct); var same = pages; await foreach (var page in same) { }")]
    [InlineData("var pages = year.QueryAllCurrent<Page>(ct); var same = pages; pages = same;")]
    [InlineData("await year.Publish(folder, new PublishOptions(), ct);")]
    [InlineData("var result = await year.Publish(folder, new PublishOptions(), ct);")]
    [InlineData("var result = await year.Publish(folder, new PublishOptions(), ct); foreach (var file in result.Files) { }")]
    [InlineData("var count = (await year.Publish(folder, new PublishOptions(), ct).ConfigureAwait(false)).Files.Count;")]
    [InlineData("await year.QueryLineage(Page.NewKey(\"1.png\"), ct);")]
    [InlineData("if (await year.QueryLineage(Page.NewKey(\"1.png\"), ct) is { } graph) { foreach (var job in graph.Jobs) { } }")]
    [InlineData("if (await year.QueryLineage(Page.NewKey(\"1.png\"), ct) is Lineage graph) { foreach (var job in graph.Jobs) { } }")]
    [InlineData("if (await year.QueryLineage(Page.NewKey(\"1.png\"), ct) is var graph) { foreach (var job in graph!.Jobs) { } }")]
    [InlineData("if (await year.QueryLineage(Page.NewKey(\"1.png\"), ct) is { Jobs.Count: > 0 }) { }")]
    [InlineData("if (await year.QueryLineage(Page.NewKey(\"1.png\"), ct) is Lineage) { }")]
    [InlineData("if (await year.QueryLineage(Page.NewKey(\"1.png\"), ct) is not { } graph) { return; } foreach (var job in graph.Jobs) { }")]
    [InlineData("if (await year.QueryLineage(Page.NewKey(\"1.png\"), ct) is Lineage and { Jobs: var jobs }) { }")]
    [InlineData("var start = (await year.QueryLineage(Page.NewKey(\"1.png\"), ct))?.Start;")]
    [InlineData("var graph = await year.QueryLineage(Page.NewKey(\"1.png\"), ct); var start = graph?.Start.Fact.ToString();")]
    public async Task NeverDisposed_IsReported(string code)
    {
        Diagnostic warning = Assert.Single(await Analyze(code));
        Assert.Equal(DiagnosticIds.ResultNotDisposed, warning.Id);
        Assert.Equal(DiagnosticSeverity.Warning, warning.Severity);
    }

    [Theory]
    [InlineData("await using var pages = year.QueryAllCurrent<Page>(ct); var count = await pages.CountAsync(ct);")]
    [InlineData("await using var pages = await Find(year, ct);")]
    [InlineData("await using (var pages = year.QueryAllCurrent<Page>(ct)) { }")]
    [InlineData("await using (year.QueryAllCurrent<Page>(ct)) { }")]
    [InlineData("var pages = year.QueryAllCurrent<Page>(ct); await using var _ = ((IAsyncDisposable) pages).ConfigureAwait(false);")]
    [InlineData("var pages = year.QueryAllCurrent<Page>(ct); await using (pages) { }")]
    [InlineData("var pages = year.QueryAllCurrent<Page>(ct); try { } finally { await pages.DisposeAsync(); }")]
    [InlineData("await year.QueryAllCurrent<Page>(ct).DisposeAsync();")]
    [InlineData("var pages = year.QueryAllCurrent<Page>(ct); _kept = pages;")]
    [InlineData("_kept = year.QueryAllCurrent<Page>(ct);")]
    [InlineData("var pages = year.QueryAllCurrent<Page>(ct); await Use(pages);")]
    [InlineData("await Use(year.QueryAllCurrent<Page>(ct));")]
    [InlineData("var pages = year.QueryAllCurrent<Page>(ct); var same = pages; await same.DisposeAsync();")]
    [InlineData("var pages = year.QueryAllCurrent<Page>(ct); var same = pages; var third = same; await third.DisposeAsync();")]
    [InlineData("var pages = year.QueryAllCurrent<Page>(ct); IAsyncDisposable result = pages; await using var _ = result.ConfigureAwait(false);")]
    [InlineData("await foreach (var page in _all.First()) { }")]
    [InlineData("var pages = _all.First(); var count = await pages.CountAsync(ct);")]
    [InlineData("_kept ??= year.QueryAllCurrent<Page>(ct);")]
    [InlineData("using var result = await year.Publish(folder, new PublishOptions(), ct); var files = result.Files;")]
    [InlineData("var result = await year.Publish(folder, new PublishOptions(), ct); result.Dispose();")]
    [InlineData("using var graph = await year.QueryLineage(Page.NewKey(\"1.png\"), ct); if (graph is null) { return; }")]
    [InlineData("if (await year.QueryLineage(Page.NewKey(\"1.png\"), ct) is { } graph) { graph.Dispose(); }")]
    [InlineData("if (await year.QueryLineage(Page.NewKey(\"1.png\"), ct) is Lineage graph) { graph.Dispose(); }")]
    [InlineData("if (await year.QueryLineage(Page.NewKey(\"1.png\"), ct) is not { } graph) { return; } using (graph) { }")]
    [InlineData("var graph = await year.QueryLineage(Page.NewKey(\"1.png\"), ct); graph?.Dispose();")]
    [InlineData("var graph = await year.QueryLineage(Page.NewKey(\"1.png\"), ct); if (graph is { Jobs.Count: > 0 }) { } graph?.Dispose();")]
    public async Task DisposedOrPassedOn_IsAccepted(string code)
    {
        Assert.Empty(await Analyze(code));
    }

    private static async Task<ImmutableArray<Diagnostic>> Analyze(string code)
    {
        string source = $$"""
            using FactsLib;

            [FactKind]
            public sealed record Page([FactKey] string Path);

            public static class Pages
            {
                private static readonly List<QueryResult<Accessor<Page>>> _all = [];
                private static QueryResult<Accessor<Page>>? _kept;

                public static async Task Run(Partition year, OutputFolder folder, CancellationToken ct)
                {
                    await Task.Yield();
                    {{code}}
                }

                private static Task<QueryResult<Accessor<Page>>> Find(Partition year, CancellationToken ct)
                {
                    return Task.FromResult(year.QueryAllCurrent<Page>(ct));
                }

                private static async Task Use(QueryResult<Accessor<Page>> pages) => await pages.DisposeAsync();
            }
            """;

        return await CompilationHelper.RunAnalyzerAsync(TestContext.Current.CancellationToken, source);
    }
}
