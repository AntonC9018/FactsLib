namespace FactsLib.Tests;

[FactKind]
public sealed record Cover([FactKey] string Author);

public sealed record ZippedInputs(Author Author);

public sealed record CoverInputs(Author Author, FinalZip Zip);

/// <summary>One rule makes a ZIP of each author, and the next one binds it.</summary>
internal sealed class CoverRules
{
    internal CoverRules(FactsBuilder facts, BlockingJobs bindBlockedBy)
    {
        facts.Kind<Author>();
        facts.Kind<FinalZip>();
        facts.Kind<Cover>();

        var zip = facts.Rule<ZippedInputs>()
            .Producing<FinalZip>()
            .Create("zip", version: 1);
        zip.Anchor(inputs => inputs.Author);
        Zip = zip;

        var bind = facts.Rule<CoverInputs>()
            .Producing<Cover>()
            .Create("bind", version: 1);
        bind.Anchor(inputs => inputs.Author);
        bind.Lookup(inputs => inputs.Zip)
            .Where((inputs, zip) => zip.Name == inputs.Author.Name)
            .BlockedBy(bindBlockedBy);
        Bind = bind;
    }

    internal Rule<ZippedInputs, FinalZip> Zip { get; }

    internal Rule<CoverInputs, Cover> Bind { get; }

    internal RuleCode RunZip()
    {
        return Zip.RunWith(
            static (chunk, _) =>
            {
                foreach (var job in chunk.Jobs)
                {
                    var author = job.Inputs.Author.Name.GetValue();
                    job.Complete(new FinalZip(Name: author, Authors: author));
                }
                return Task.CompletedTask;
            },
            chunkSize: 1);
    }
}
