using Microsoft.Data.Sqlite;

namespace FactsLib.Tests;

[FactKind]
public sealed record Scan([FactKey] string Path, int PageCount, string? Scanner = null);

[FactKind]
public sealed record ScanPage([FactKey] PageKey Key, string Text);

public sealed record SplitInputs(Scan Pdf);

public sealed record ClassifyInputs(ScanPage Page);

/// <summary>The rules of chapters 3 and 4 of the guide that have no lookups, without files.</summary>
internal sealed class ThesisRules
{
    internal ThesisRules(FactsBuilder facts, int classifyVersion = 1)
    {
        facts.Kind<Scan>();
        facts.Kind<ScanPage>();
        facts.Kind<Classification>();

        var split = facts.Rule<SplitInputs>()
            .ProducingMany<ScanPage>()
            .Create("split", version: 1);
        split.Anchor(i => i.Pdf)
            .InvalidatedWhenAnyOfTheseChange(p => p.PageCount);
        Split = split;

        var classify = facts.Rule<ClassifyInputs>()
            .Producing<Classification>()
            .Create("classify", version: classifyVersion);
        classify.Anchor(i => i.Page);
        Classify = classify;
    }

    internal Rule<SplitInputs, ScanPage[]> Split { get; }

    internal Rule<ClassifyInputs, Classification> Classify { get; }

    internal static Task<RuleDatabase<ThesisRules>> CreateDatabase(TimeSpan? busyTimeout = null) =>
        RuleDatabase<ThesisRules>.Create(static facts => new ThesisRules(facts), busyTimeout);
}

/// <summary>Reads the views that show the current facts to other programs, in the order of the engine.</summary>
internal static class ThesisViews
{
    internal static List<ScanPage> ReadPagesInView<TRules>(this RuleDatabase<TRules> database)
    {
        return database.Read(
            "SELECT p0, p1, p2 FROM facts_k1_current ORDER BY _fact_id",
            static row =>
            {
                var key = ReadPageKey(row);
                var text = row.GetString(2);
                return new ScanPage(key, text);
            });
    }

    internal static List<PageKey> ReadClassifiedPagesInView<TRules>(this RuleDatabase<TRules> database) =>
        database.Read("SELECT p0, p1 FROM facts_k2_current ORDER BY _fact_id", ReadPageKey);

    private static PageKey ReadPageKey(SqliteDataReader row)
    {
        var pdf = row.GetString(0);
        var number = row.GetInt32(1);
        return new PageKey(pdf, number);
    }
}

/// <summary>The code of the rules. It works like the one in chapter 4, but on text instead of images.</summary>
internal static class ThesisJobs
{
    /// <summary>Goes through both rules once, in a run of its own.</summary>
    internal static Task RunBoth(this RuleDatabase<ThesisRules> database)
    {
        var rules = database.Declarations;
        return database.RunOnce(
            rules.Split.RunWith(Split, chunkSize: 10),
            rules.Classify.RunWith(Classify, chunkSize: 10));
    }

    internal static Task Split(Chunk<SplitInputs, ScanPage[]> chunk, CancellationToken ct)
    {
        foreach (var job in chunk.Jobs)
        {
            var path = job.Inputs.Pdf.Path.GetValue();
            var pages = new ScanPage[job.Inputs.Pdf.PageCount];
            for (int i = 0; i < pages.Length; i++)
            {
                var key = new PageKey(path, Number: i + 1);
                string text = i == 0 ? "title" : "body";
                pages[i] = new ScanPage(key, text);
            }
            job.Complete(pages);
        }
        return Task.CompletedTask;
    }

    internal static Task Classify(Chunk<ClassifyInputs, Classification> chunk, CancellationToken ct)
    {
        return Parallel.ForEachAsync(
            chunk.Jobs,
            ct,
            static async (job, ct) =>
            {
                await Task.Yield();
                job.Complete(ClassificationOf(job));
            });
    }

    internal static Classification ClassificationOf(Job<ClassifyInputs, Classification> job)
    {
        var page = job.Inputs.Page;
        var type = page.Text.GetValue() == "title" ? DocType.Title : DocType.Other;
        return new Classification(page.Key.GetValue(), type, Name: null, Count: null);
    }
}
