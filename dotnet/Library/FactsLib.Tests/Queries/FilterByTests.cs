namespace FactsLib.Tests;

public sealed class FilterByTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Fact]
    public async Task AKindCreatesAFilterByProperties()
    {
        using var temp = new TempFolder();
        await using var database = await SampleDatabase.Open(temp, Ct);
        var samples = database.Samples;

        var byGroup = samples.FilterBy(sample => sample.Key.Group);
        var byGroupAndNumber = samples.FilterBy(sample => sample.Key.Group, sample => sample.Key.Number);
        var byNote = samples.FilterBy(sample => sample.Note);
        var byThree = samples.FilterBy(sample => sample.Type, sample => sample.Flag, sample => sample.File.Hash);

        await database.AssertFinds(byGroup.With("first"), static s => s.Key.Group == "first", count: 2, Ct);
        await database.AssertFinds(byGroup.With("second"), static s => s.Key.Group == "second", count: 1, Ct);
        await database.AssertFinds(byGroupAndNumber.With("first", 3), static s => s.Id == 3, count: 1, Ct);
        await database.AssertFinds(byNote.With("third"), static s => s.Note == "third", count: 1, Ct);
        await database.AssertFinds(byNote.With(value: null), static s => s.Note is null, count: 1, Ct);
        var likeFirst = byThree.With(DocType.Title, second: true, SampleDatabase.First.File.Hash);
        await database.AssertFinds(likeFirst, static s => s.Id == 1, count: 1, Ct);
    }

    [Fact]
    public async Task ARuleCreatesAFilterByTheKeyOfTheAnchor()
    {
        await using var database = await ThesisRules.CreateDatabase();
        var rules = database.Declarations;
        using (var changes = database.Partition.NewChangeSet())
        {
            changes.RecordRange([new Scan("a.pdf", PageCount: 2), new Scan("b.pdf", PageCount: 1)]);
            await changes.Save(Ct);
        }
        await database.RunBoth();

        var ofPdf = rules.Classify.FilterBy(inputs => inputs.Page.Key.Pdf);

        var ofA = ofPdf.With("a.pdf").ForAnchor<ScanPage>();
        await using var found = database.Partition.QueryCurrent(ofA, Ct);
        var pages = new List<PageKey>();
        await foreach (var page in found)
        {
            pages.Add(page.GetValue().Key);
        }
        PageKey[] expected = [new("a.pdf", 1), new("a.pdf", 2)];
        Assert.Equal(expected: expected, actual: pages.OrderBy(static page => page.Number));
    }

    [Fact]
    public async Task AFilterOfARuleOnlyUsesTheKeyOfTheAnchor()
    {
        await using var database = await ThesisRules.CreateDatabase();
        var rules = database.Declarations;

        var error = Assert.Throws<ArgumentException>(
            paramName: "filter",
            FindByText);

        Assert.Contains(
            expectedSubstring: "the key of `Page`, the anchor",
            actualString: error.Message,
            StringComparison.Ordinal);

        object FindByText() => rules.Classify.FilterBy(inputs => inputs.Page.Text);
    }
}
