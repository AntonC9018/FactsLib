using System.Collections.Concurrent;
using System.IO.Compression;
using System.Text.Json;

namespace FactsLib.Tests.Cohort;

/// <summary>The code of the rules. A scan is a JSON file with its pages, so splitting and OCR take no time.</summary>
internal sealed class CohortJobs
{
    /// <summary>With the real time in them, no two ZIPs would be the same.</summary>
    private static readonly DateTimeOffset ZipTime = new(year: 2026, month: 1, day: 1, hour: 0, minute: 0, second: 0, TimeSpan.Zero);

    internal const string ThesisName = "Thesis";

    private static readonly PageKind[] RequiredForms =
    [
        PageKind.TitlePage,
        PageKind.Aviz,
        PageKind.Formular,
        PageKind.Declaration,
    ];

    private readonly ConcurrentQueue<string> _started = new();

    internal CohortJobs(CohortRules rules)
    {
        Code =
        [
            rules.Split.RunWith((chunk, ct) => RunEach(chunk.Jobs, Split, ct), chunkSize: 4),
            rules.ReadPage.RunWith((chunk, ct) => RunEach(chunk.Jobs, ReadPage, ct), chunkSize: 10),
            rules.ReadThesis.RunWith((chunk, ct) => RunEach(chunk.Jobs, ReadThesis, ct), chunkSize: 10),
            rules.AssignThesis.RunWith((chunk, ct) => RunEach(chunk.Jobs, AssignThesis, ct), chunkSize: 10),
            rules.AssignPages.RunWith((chunk, ct) => RunEach(chunk.Jobs, AssignPages, ct), chunkSize: 10),
            rules.Pack.RunWith((chunk, ct) => RunEach(chunk.Jobs, Pack, ct), chunkSize: 4),
        ];
    }

    internal RuleCode[] Code { get; }

    /// <summary>Is called at the start of each job with its name.</summary>
    internal Action<string>? OnStarted { get; set; }

    /// <summary>Returns the names of the jobs that ran since the last call, sorted.</summary>
    internal string[] TakeStarted()
    {
        string[] started = [.. _started.Order(StringComparer.Ordinal)];
        _started.Clear();
        return started;
    }

    private static Task RunEach<TJob>(
        IEnumerable<TJob> jobs,
        Func<TJob, CancellationToken, Task> run,
        CancellationToken ct)
    {
        return Parallel.ForEachAsync(jobs, ct, async (job, ct) => await run(job, ct));
    }

    private void Start(string name)
    {
        _started.Enqueue(name);
        OnStarted?.Invoke(name);
    }

    private async Task Split(Job<SplitInputs, Page[]> job, CancellationToken ct)
    {
        var path = job.Inputs.Scan.Path.GetValue();
        Start($"split {path}");
        PageEntry[] entries;
        try
        {
            await using var file = job.Inputs.Scan.File.OpenRead();
            entries = (await Deserialize<PageEntry[]>(file, ct))!;
        }
        catch (JsonException e)
        {
            job.Fail(e);
            return;
        }
        var pages = new List<Page>();
        foreach (var entry in entries)
        {
            await using var image = job.CreateFile($"{entry.Number}.png");
            await JsonSerializer.SerializeAsync(image.Stream, entry, MockCohort.JsonOptions, ct);
            var key = new PageKey(path, entry.Number);
            pages.Add(new Page(key, await image.Complete(ct)));
        }
        job.Complete([.. pages]);
    }

    private async Task ReadPage(Job<ReadPageInputs, PageText> job, CancellationToken ct)
    {
        var key = job.Inputs.Page.Key.GetValue();
        Start($"read {key.Pdf} {key.Number}");
        await using var image = job.Inputs.Page.Image.OpenRead();
        var entry = await Deserialize<PageEntry>(image, ct);
        job.Complete(new PageText(key, entry!.Kind, entry.Language, Name: entry.Name, Title: entry.Title));
    }

    private async Task ReadThesis(Job<ReadThesisInputs, ThesisAuthor> job, CancellationToken ct)
    {
        var path = job.Inputs.Thesis.Path.GetValue();
        Start($"read {path}");
        await using var file = job.Inputs.Thesis.File.OpenRead();
        var entry = await Deserialize<ThesisPdfEntry>(file, ct);
        job.Complete(new ThesisAuthor(Thesis: path, Name: entry!.TitlePageNames[0]));
    }

    private Task AssignThesis(Job<AssignThesisInputs, ThesisOwner?> job, CancellationToken ct)
    {
        var author = job.Inputs.Author.GetValue();
        Start($"assign {author.Thesis}");
        var matcher = new StudentMatcher(job.Inputs.Students.Select(static student => student.GetValue()));
        ThesisOwner? owner = null;
        if (matcher.FindByName(author.Name) is { } student)
        {
            owner = new ThesisOwner(author.Thesis, student);
        }
        job.Complete(owner);
        return Task.CompletedTask;
    }

    private Task AssignPages(Job<AssignPagesInputs, PageOwner[]> job, CancellationToken ct)
    {
        Start($"assign {job.Inputs.Scan.Path}");
        var matcher = new StudentMatcher(job.Inputs.Students.Select(static student => student.GetValue()));
        PageText[] texts =
        [
            .. job.Inputs.Texts
                .Select(static text => text.GetValue())
                .OrderBy(static text => text.Page.Number),
        ];
        job.Complete(PageAssignment.Assign(texts, matcher));
        return Task.CompletedTask;
    }

    private async Task Pack(Job<PackInputs, PackOutputs> job, CancellationToken ct)
    {
        var student = job.Inputs.Student.GetValue();
        Start($"pack {student.Name}");
        // The later one of two scans of a form counts, since it is usually there to fix the earlier one.
        var pages = job.Inputs.Texts
            .Select(static text => text.GetValue())
            .OrderBy(static text => text.Page.Pdf, StringComparer.Ordinal)
            .ThenBy(static text => text.Page.Number)
            .GroupBy(FormOf)
            .ToDictionary(
                keySelector: static form => form.Key,
                elementSelector: static form => form.Last().Page);
        var missing = RequiredForms
            .Select(static form => $"{form}")
            .Where(form => !pages.ContainsKey(form))
            .ToList();
        if (job.Inputs.Thesis is null)
        {
            missing.Insert(index: 0, ThesisName);
        }
        var completeness = new Completeness(student.Id, Missing: string.Join(", ", missing));
        if (missing.Count > 0)
        {
            job.Complete(new PackOutputs(completeness, Package: null));
            return;
        }

        var images = job.Inputs.Pages.ToDictionary(
            keySelector: static page => page.Key.GetValue(),
            elementSelector: static page => page.Image.GetValue());
        await using var zip = job.CreateFile($"{student.Name}.zip");
        await using (var archive = new ZipArchive(zip.Stream, ZipArchiveMode.Create, leaveOpen: true))
        {
            await Add(archive, ThesisName, job.Inputs.Thesis!.Value.File.GetValue(), ct);
            foreach (var (form, page) in pages.OrderBy(static form => form.Key, StringComparer.Ordinal))
            {
                await Add(archive, form, images[page], ct);
            }
        }
        job.Complete(new PackOutputs(completeness, new Package(student.Id, await zip.Complete(ct))));
    }

    private static string FormOf(PageText text)
    {
        if (text is { Kind: PageKind.TitlePage, Language: PageLanguage.Ru })
        {
            return "TitlePageRu";
        }
        return $"{text.Kind}";
    }

    private static async Task Add(ZipArchive archive, string name, FactFile content, CancellationToken ct)
    {
        var entry = archive.CreateEntry(name);
        entry.LastWriteTime = ZipTime;
        await using var source = content.OpenRead();
        await using var target = await entry.OpenAsync(ct);
        await source.CopyToAsync(target, ct);
    }

    private static ValueTask<T?> Deserialize<T>(Stream stream, CancellationToken ct) =>
        JsonSerializer.DeserializeAsync<T>(stream, MockCohort.JsonOptions, ct);
}
