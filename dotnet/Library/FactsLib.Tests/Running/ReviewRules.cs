namespace FactsLib.Tests;

[FactKind]
public sealed record Review([FactKey] PageKey Page, int LastNumber, string? Twin);

public sealed record ReviewInputs(ScanPage Page, Classification Classification, ScanPage? Twin, ScanPage Last);

/// <summary>
/// The rules of <see cref="ThesisRules" />, and one with lookups that find nothing, one fact or several.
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
    }

    internal ThesisRules Thesis { get; }

    internal Rule<ReviewInputs, Review> Review { get; }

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
