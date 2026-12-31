namespace FactsLib.Tests;

public sealed class CreatedFilterTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Fact]
    public async Task AKindGivesTheLambdaItsType()
    {
        using var temp = new TempFolder();
        await using var database = await SampleDatabase.Open(temp, Ct);
        var samples = database.Samples;

        var isTitle = samples.CreateFilter(sample => sample.Type == DocType.Title);
        var inGroup = samples.CreateFilter<string>((sample, group) => sample.Key.Group == group);
        var hasGroupAndNumber = samples.CreateFilter<string, int>(
            (sample, group, number) => sample.Key.Group == group && sample.Key.Number == number);
        var hasAnyId = samples.CreateFilter<int, int, int>(
            (sample, first, second, third) => sample.Id == first || sample.Id == second || sample.Id == third);

        await database.AssertFinds(isTitle, static s => s.Type == DocType.Title, count: 1, Ct);
        await database.AssertFinds(inGroup.With("first"), static s => s.Key.Group == "first", count: 2, Ct);
        await database.AssertFinds(inGroup.With("second"), static s => s.Key.Group == "second", count: 1, Ct);
        await database.AssertFinds(hasGroupAndNumber.With("first", 3), static s => s.Id == 3, count: 1, Ct);
        var firstOrThird = hasAnyId.With(first: 1, second: 3, third: 5);
        await database.AssertFinds(firstOrThird, static s => s.Id is 1 or 3, count: 2, Ct);
    }

    [Fact]
    public async Task ARuleGivesTheLambdaItsInputs()
    {
        await using var database = await ThesisRules.CreateDatabase();
        var rules = database.Declarations;
        using (var changes = database.Partition.NewChangeSet())
        {
            changes.RecordRange([new Scan("a.pdf", PageCount: 2), new Scan("b.pdf", PageCount: 1)]);
            await changes.Save(Ct);
        }
        await database.RunBoth();

        var ofPdf = rules.Classify.CreateFilter<string>((inputs, pdf) => inputs.Page.Key.Pdf == pdf);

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

        object FindByText() => rules.Classify.CreateFilter<string>((inputs, text) => inputs.Page.Text == text);
    }
}
