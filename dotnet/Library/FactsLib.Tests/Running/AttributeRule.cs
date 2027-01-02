namespace FactsLib.Tests;

[FactKind]
public sealed record PageOwner([FactKey] PageKey Page, string Student);

public sealed record AttributeInputs(
    Scan Pdf,
    FactCollection<ScanPage> Pages,
    FactCollection<Classification> Classifications);

/// <summary>The rule of chapter 7 of the guide, which finds whose page is whose.</summary>
internal static class AttributeRule
{
    internal static Rule<AttributeInputs, PageOwner[]> Declare(FactsBuilder facts)
    {
        facts.Kind<Scan>();
        facts.Kind<ScanPage>();
        facts.Kind<Classification>();
        facts.Kind<PageOwner>();
        var attribute = facts.Rule<AttributeInputs>()
            .ProducingMany<PageOwner>()
            .Create("attribute", version: 1);
        attribute.Anchor(inputs => inputs.Pdf)
            .InvalidatedWhenAnyOfTheseChange(pdf => pdf.Path);
        attribute.LookupSet(inputs => inputs.Pages)
            .Where((inputs, page) => page.Key.Pdf == inputs.Pdf.Path)
            .InvalidatedWhenAnyOfTheseChange(page => page.Key)
            .BlockedIfEmpty();
        attribute.LookupSet(inputs => inputs.Classifications)
            .Match(
                inputs => inputs.Pages,
                (page, classification) => classification.Page == page.Key,
                match => match.BlockedIfUnmatched())
            .InvalidatedWhenAnyOfTheseChange(classification => new { classification.Type, classification.Name });
        return attribute;
    }

    internal static Task Run(Chunk<AttributeInputs, PageOwner[]> chunk, CancellationToken ct)
    {
        foreach (var job in chunk.Jobs)
        {
            var byPage = new Dictionary<Accessor<PageKey>, Accessor<Classification>>();
            foreach (var classification in job.Inputs.Classifications)
            {
                byPage[classification.Page] = classification;
            }

            string? student = null;
            var owners = new List<PageOwner>();
            foreach (var page in job.Inputs.Pages.SortedBy(page => page.Key.Number))
            {
                var classification = byPage[page.Key];
                if (classification.Name is { } name)
                {
                    student = name.GetValue();
                }
                if (student != null && classification.Type != DocType.Other)
                {
                    var owner = new PageOwner(page.Key.GetValue(), student);
                    owners.Add(owner);
                }
            }
            job.Complete(owners.ToArray());
        }
        return Task.CompletedTask;
    }
}
