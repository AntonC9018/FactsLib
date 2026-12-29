namespace FactsLib.Tests;

/// <summary>A file of an input folder.</summary>
internal readonly record struct ModelScan(string Text, int Day)
{
    /// <summary>Whether the engine thinks that the file did not change, without reading it.</summary>
    internal bool LooksLike(ModelScan other) => Text.Length == other.Text.Length && Day == other.Day;
}

/// <summary>A file that a job or change set wrote, with the text that was recorded.</summary>
internal readonly record struct ModelImage(string FullPath, string Name, string Text);

/// <summary>A problem that the check should report.</summary>
internal readonly record struct ModelProblem(string FullPath, FileProblemKind Problem);

/// <summary>
/// What <see cref="FileDatabase" /> should have, written down in the simplest way. Each PDF has one page that the rule
/// draws, and any page can have a manual entry.
/// </summary>
internal sealed class FileModel(string scansPath)
{
    /// <summary>The PDFs that are on disk, by name.</summary>
    internal Dictionary<string, ModelScan> ScansOnDisk { get; } = [];

    /// <summary>The PDFs that are recorded, by name.</summary>
    internal Dictionary<string, ModelScan> Scans { get; } = [];

    /// <summary>The text for which the page of a PDF was last drawn, or null if that failed.</summary>
    internal Dictionary<string, string?> DrawnFor { get; } = [];

    /// <summary>The pages that were drawn, also those of PDFs that were retracted since.</summary>
    internal Dictionary<string, ModelImage> Drawn { get; } = [];
    internal Dictionary<PageKey, ModelImage> Entered { get; } = [];

    /// <summary>The texts of written files that something else changed, or null for those that it deleted.</summary>
    internal Dictionary<string, string?> Damaged { get; } = [];

    internal string PathOf(string name) => Path.Combine(path1: scansPath, path2: name);

    /// <summary>What reading the file on disk for a fact returns.</summary>
    internal ModelScan ReadInput(string name)
    {
        var onDisk = ScansOnDisk[name];
        if (Scans.TryGetValue(name, out var recorded) && recorded.LooksLike(onDisk))
        {
            return recorded;
        }
        return onDisk;
    }

    internal void Record(string name)
    {
        Scans[name] = ReadInput(name);
    }

    /// <summary>The PDFs whose page must be drawn.</summary>
    internal HashSet<string> GetPending()
    {
        return Scans
            .Where(scan => DrawnFor.GetValueOrDefault(scan.Key) != scan.Value.Text)
            .Select(static scan => scan.Key)
            .ToHashSet();
    }

    /// <summary>The current pages. Nothing that jobs do makes an entry stale.</summary>
    internal IEnumerable<ModelPage> GetPagesToPublish()
    {
        var pending = GetPending();
        return GetPages()
            .Select(page =>
            {
                var (key, image) = page;
                var jobMayRun = !Entered.ContainsKey(key) && pending.Contains(key.Pdf);
                return new ModelPage(key, image, jobMayRun);
            });
    }

    internal Dictionary<PageKey, ModelImage> GetPages()
    {
        var pages = new Dictionary<PageKey, ModelImage>();
        foreach (var name in Scans.Keys)
        {
            if (Drawn.TryGetValue(name, out var image))
            {
                pages[FileDatabase.PageOf(name)] = image;
            }
        }
        foreach (var (key, image) in Entered)
        {
            pages[key] = image;
        }
        return pages;
    }

    /// <summary>
    /// The files that a cleanup keeps. A page that was drawn comes back if its entry is withdrawn or its PDF is
    /// recorded again.
    /// </summary>
    internal IEnumerable<string> GetKeptFiles()
    {
        return Drawn.Values
            .Concat(Entered.Values)
            .Select(static image => image.FullPath)
            .Distinct()
            .Where(path => !IsDeleted(path));
    }

    /// <summary>The text of a written file, or null if it was deleted.</summary>
    internal string? ReadImage(ModelImage image) => Damaged.GetValueOrDefault(key: image.FullPath, defaultValue: image.Text);

    private bool IsDeleted(string path)
    {
        var isDamaged = Damaged.TryGetValue(key: path, value: out var text);
        return isDamaged && text is null;
    }

    /// <summary>Compares the files of the current facts, and remembers the times of those with the same text.</summary>
    internal HashSet<ModelProblem> Check(FileHashing hashing)
    {
        var problems = new HashSet<ModelProblem>();
        foreach (var (name, recorded) in Scans.ToArray())
        {
            var path = PathOf(name);
            if (!ScansOnDisk.TryGetValue(name, out var onDisk))
            {
                Add(path: path, recorded: recorded.Text, found: null);
                continue;
            }
            if (hashing == FileHashing.IfSizeOrTimeChanged && recorded.LooksLike(onDisk))
            {
                continue;
            }
            Add(path: path, recorded: recorded.Text, found: onDisk.Text);
            if (recorded.Text == onDisk.Text)
            {
                Scans[name] = onDisk;
            }
        }
        foreach (var image in GetPages().Values)
        {
            var found = ReadImage(image);
            Add(path: image.FullPath, recorded: image.Text, found: found);
        }
        return problems;

        void Add(string path, string recorded, string? found)
        {
            if (found is null)
            {
                problems.Add(new ModelProblem(path, FileProblemKind.Missing));
            }
            else if (found != recorded)
            {
                problems.Add(new ModelProblem(path, FileProblemKind.Changed));
            }
        }
    }
}
