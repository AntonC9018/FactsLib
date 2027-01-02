namespace FactsLib.Tests;

[FactKind]
public sealed record Author([FactKey] string Name);

[FactKind]
public sealed record Advisor([FactKey] string Author, string Name);

[FactKind]
public sealed record Bundle([FactKey] string Author, string Advisor);

[FactKind]
public sealed record FinalZip([FactKey] string Name, string Authors);

public sealed record BundleInputs(Author Author, Advisor Advisor);

public sealed record ZipInputs(FactCollection<Bundle> Bundles);

/// <summary>Each author with an advisor gets a bundle, and one ZIP has all bundles that there are.</summary>
internal sealed class BundleRules
{
    internal BundleRules(FactsBuilder facts, BlockingJobs zipBlockedBy = default)
    {
        facts.Kind<Author>();
        facts.Kind<Advisor>();
        facts.Kind<Bundle>();
        facts.Kind<FinalZip>();

        var pack = facts.Rule<BundleInputs>()
            .Producing<Bundle>()
            .Create("pack", version: 1);
        pack.Anchor(inputs => inputs.Author);
        pack.Lookup(inputs => inputs.Advisor)
            .Where((inputs, advisor) => advisor.Author == inputs.Author.Name);
        Pack = pack;

        var zip = facts.Rule<ZipInputs>()
            .Producing<FinalZip>()
            .Create("zip", version: 1);
        zip.LookupSet(inputs => inputs.Bundles)
            .BlockedBy(zipBlockedBy);
        Zip = zip;
    }

    internal Rule<BundleInputs, Bundle> Pack { get; }

    internal Rule<ZipInputs, FinalZip> Zip { get; }

    internal static Task<RuleDatabase<BundleRules>> CreateDatabase(BlockingJobs zipBlockedBy = default) =>
        RuleDatabase<BundleRules>.Create(facts => new BundleRules(facts, zipBlockedBy));

    /// <param name="failing">The job of this author fails.</param>
    internal RuleCode PackWith(string? failing = null)
    {
        return Pack.RunWith(
            (chunk, _) =>
            {
                foreach (var job in chunk.Jobs)
                {
                    var author = job.Inputs.Author.Name.GetValue();
                    if (author == failing)
                    {
                        job.Fail("The disk is full.");
                        continue;
                    }
                    var advisor = job.Inputs.Advisor.Name.GetValue();
                    job.Complete(new Bundle(Author: author, Advisor: advisor));
                }
                return Task.CompletedTask;
            },
            chunkSize: 1);
    }

    internal RuleCode RunZip()
    {
        return Zip.RunWith(
            static (chunk, _) =>
            {
                foreach (var job in chunk.Jobs)
                {
                    var authors = job.Inputs.Bundles
                        .Select(static bundle => bundle.Author.GetValue())
                        .Order(StringComparer.Ordinal);
                    string text = string.Join(", ", authors);
                    job.Complete(new FinalZip(Name: "all", Authors: text));
                }
                return Task.CompletedTask;
            },
            chunkSize: 1);
    }
}
