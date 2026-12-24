namespace FactsLib.Tests;

[FactKind]
public sealed record Review([FactKey] PageKey Page, int LastNumber, string? Twin);

public sealed record ReviewInputs(ScanPage Page, Classification Classification, ScanPage? Twin, ScanPage Last);

/// <param name="Page">The page.</param>
/// <param name="Found">Names all facts that the job found.</param>
[FactKind]
public sealed record Gathering([FactKey] PageKey Page, string Found);

/// <param name="Page">The page.</param>
/// <param name="Others">The other pages of the PDF.</param>
/// <param name="Classifications">Those of the other pages, except titles.</param>
/// <param name="Named">The pages whose text is the name in one of the classifications.</param>
/// <param name="Twins">The classifications that have the same name as one of the first set, or also none.</param>
/// <param name="Counted">The classifications with a count, if another of the PDF is in the first set and has none.</param>
public sealed record GatherInputs(
    ScanPage Page,
    FactCollection<ScanPage> Others,
    FactCollection<Classification> Classifications,
    FactCollection<ScanPage> Named,
    FactCollection<Classification> Twins,
    FactCollection<Classification> Counted);

/// <summary>
/// The rules of <see cref="ThesisRules" />, one with lookups that find nothing, one fact or several, and one with sets
/// that search with each other.
/// </summary>
internal sealed class ReviewRules
{
    internal ReviewRules(FactsBuilder facts, int classifyVersion = 1)
    {
        Thesis = new ThesisRules(facts, classifyVersion);
        facts.Kind<Review>();
        var review = facts.Rule<ReviewInputs>()
            .Producing<Review>()
            .Create("review", version: 1);
        review.Anchor(i => i.Page);
        review.Lookup(i => i.Classification)
            .Where((i, c) => c.Page == i.Page.Key)
            .InvalidatedWhenAnyOfTheseChange(c => c.Type);
        review.Lookup(i => i.Twin)
            .Where((i, p) => p.Text == i.Classification.Name);
        review.Lookup(i => i.Last)
            .Where((i, p) => p.Key.Pdf == i.Page.Key.Pdf)
            .PickMaxBy(p => p.Key.Number)
            .InvalidatedOnlyByExistence();
        Review = review;

        facts.Kind<Gathering>();
        var gather = facts.Rule<GatherInputs>()
            .Producing<Gathering>()
            .Create("gather", version: 1);
        gather.Anchor(inputs => inputs.Page)
            .InvalidatedWhenAnyOfTheseChange(page => page.Key);
        gather.LookupSet(inputs => inputs.Others)
            .Where((inputs, other) => other.Key.Pdf == inputs.Page.Key.Pdf)
            .Where((inputs, other) => other.Key.Number != inputs.Page.Key.Number)
            .InvalidatedOnlyByExistence()
            .BlockedIfEmpty();
        gather.LookupSet(inputs => inputs.Classifications)
            .Where((_, classification) => classification.Type != DocType.Title)
            .Match(
                inputs => inputs.Others,
                (other, classification) => classification.Page == other.Key,
                match => match.BlockedIfUnmatched())
            .InvalidatedOnlyByExistence();
        gather.LookupSet(inputs => inputs.Named)
            .Match(
                inputs => inputs.Classifications,
                (classification, named) => named.Text == classification.Name,
                match => match.BlockedIfNullOrUnmatched())
            .InvalidatedOnlyByExistence();
        gather.LookupSet(inputs => inputs.Twins)
            .Match(
                inputs => inputs.Classifications,
                (classification, twin) => twin.Name == classification.Name
                    && twin.Page.Number != classification.Page.Number)
            .InvalidatedOnlyByExistence();
        gather.LookupSet(inputs => inputs.Counted)
            .Where((_, counted) => counted.Count != null)
            .Match(
                inputs => inputs.Classifications,
                (classification, counted) => counted.Page.Pdf == classification.Page.Pdf && classification.Count == null)
            .InvalidatedOnlyByExistence();
        Gather = gather;
    }

    internal ThesisRules Thesis { get; }

    internal Rule<ReviewInputs, Review> Review { get; }

    internal Rule<GatherInputs, Gathering> Gather { get; }

    internal static Gathering GatheringOf(Job<GatherInputs, Gathering> job)
    {
        var inputs = job.Inputs;
        return NewGathering(
            inputs.Page.Key.GetValue(),
            others: inputs.Others.Select(static page => page.Key.GetValue()),
            inputs.Classifications.Select(static classification => classification.GetValue()),
            named: inputs.Named.Select(static page => page.Key.GetValue()),
            twins: inputs.Twins.Select(static twin => twin.Page.GetValue()),
            counted: inputs.Counted.Select(static counted => counted.Page.GetValue()));
    }

    /// <summary>Gives the same whatever the order of the facts in a set.</summary>
    internal static Gathering NewGathering(
        PageKey page,
        IEnumerable<PageKey> others,
        IEnumerable<Classification> classifications,
        IEnumerable<PageKey> named,
        IEnumerable<PageKey> twins,
        IEnumerable<PageKey> counted)
    {
        var classificationNames = classifications.Select(static it => $"{it.Page} {it.Name} {it.Count}");
        IEnumerable<string>[] sets =
        [
            others.Select(static key => $"{key}"),
            classificationNames,
            named.Select(static key => $"{key}"),
            twins.Select(static key => $"{key}"),
            counted.Select(static key => $"{key}"),
        ];
        var texts = sets.Select(static set => string.Join(", ", set.Order(StringComparer.Ordinal)));
        var found = string.Join("; ", texts);
        return new Gathering(page, found);
    }

    internal static Review ReviewOf(Job<ReviewInputs, Review> job)
    {
        var inputs = job.Inputs;
        Assert.Equal(expected: inputs.Page.Key.GetValue(), actual: inputs.Classification.Page.GetValue());
        return new Review(
            inputs.Page.Key.GetValue(),
            LastNumber: inputs.Last.Key.Number,
            Twin: inputs.Twin?.Key.ToString());
    }
}
