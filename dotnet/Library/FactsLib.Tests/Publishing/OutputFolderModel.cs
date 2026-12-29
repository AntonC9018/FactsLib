namespace FactsLib.Tests;

/// <summary>A current page, with whether its job must run.</summary>
internal readonly record struct ModelPage(PageKey Key, ModelImage Image, bool JobMayRun);

/// <summary>What publishing should report about a file.</summary>
/// <param name="Path">Its path in the output folder.</param>
/// <param name="Status">What was done with it.</param>
/// <param name="JobMayRun">Whether a job of its facts must run.</param>
/// <param name="Pages">The keys of its facts, in order, as one text.</param>
internal readonly record struct ModelPublishedFile(string Path, PublishStatus Status, bool JobMayRun, string Pages);

/// <summary>
/// The folder that <see cref="FileDatabase" /> publishes to, written down in the simplest way. No two names differ only
/// in case.
/// </summary>
/// <param name="files">Knows the files that are published.</param>
internal sealed class OutputFolderModel(FileModel files)
{
    /// <summary>The texts of the files in the folder.</summary>
    internal Dictionary<string, string> OnDisk { get; } = [];

    /// <summary>The names and texts that a page ever had.</summary>
    internal HashSet<(string Name, string Text)> Recorded { get; } = [];

    /// <summary>The pages that ever had a file with a name.</summary>
    internal HashSet<(string Name, PageKey Page)> Owners { get; } = [];

    internal static string NameKeys(IEnumerable<PageKey> keys)
    {
        var names = keys
            .Select(static key => key.Pdf)
            .Order(StringComparer.Ordinal);
        return string.Join(separator: ", ", values: names);
    }

    /// <summary>Returns what should be reported, and changes the folder unless it is a dry run.</summary>
    internal List<ModelPublishedFile> Publish(PublishOptions options)
    {
        var current = files
            .GetPagesToPublish()
            .ToLookup(
                keySelector: static page => page.Image.Name,
                elementSelector: static page => page);
        var names = Recorded
            .Select(static recorded => recorded.Name)
            .Distinct()
            .Order(StringComparer.Ordinal)
            .ToArray();
        var after = new Dictionary<string, string>(OnDisk);
        // A file can have the name of a folder that will be empty, so these go first.
        foreach (var name in names)
        {
            var isKept = current[name].Any() && !Collides(name, current);
            if (IsOurs(name) && !isKept)
            {
                after.Remove(name);
            }
        }

        var reported = new List<ModelPublishedFile>();
        foreach (var name in names)
        {
            var pages = current[name].ToArray();
            var status = Decide(name, current, after, options);
            if (status is not { } known)
            {
                continue;
            }
            if (known is PublishStatus.Added or PublishStatus.Replaced or PublishStatus.Overwritten)
            {
                after[name] = pages[0].Image.Text;
            }
            var keys = NameKeys(pages.Select(static page => page.Key));
            var jobMayRun = pages.Any(static page => page.JobMayRun);
            reported.Add(new ModelPublishedFile(Path: name, known, jobMayRun, Pages: keys));
        }
        KeepOlderCopies(reported, current, after);

        if (!options.DryRun)
        {
            OnDisk.Clear();
            foreach (var (name, text) in after)
            {
                OnDisk[name] = text;
            }
        }
        return reported;
    }

    /// <summary>
    /// The old file of a page whose new one failed stays, unless a file that was copied needs its name.
    /// </summary>
    private void KeepOlderCopies(
        List<ModelPublishedFile> reported,
        ILookup<string, ModelPage> current,
        Dictionary<string, string> after)
    {
        var failed = reported
            .Where(static file => file.Status == PublishStatus.Failed)
            .SelectMany(file => current[file.Path])
            .Select(static page => page.Key)
            .ToHashSet();
        var copied = reported
            .Where(static file =>
                file.Status is PublishStatus.Added or PublishStatus.Replaced or PublishStatus.Overwritten)
            .Select(static file => file.Path)
            .ToArray();
        var kept = reported
            .Where(static file => file.Status == PublishStatus.Deleted)
            .Select(static file => file.Path)
            .Where(name => failed.Any(page => Owners.Contains((name, page))))
            .Where(name => !copied.Any(other => IsEitherIn(left: name, right: other)))
            .ToHashSet();
        foreach (var name in kept)
        {
            after[name] = OnDisk[name];
        }
        reported.RemoveAll(file => kept.Contains(file.Path));
    }

    /// <summary>Returns nothing if the file is not reported.</summary>
    private PublishStatus? Decide(
        string name,
        ILookup<string, ModelPage> current,
        Dictionary<string, string> after,
        PublishOptions options)
    {
        var text = OnDisk.GetValueOrDefault(name);
        var isOnDisk = text is not null;
        if (!current[name].Any())
        {
            if (!isOnDisk)
            {
                return null;
            }
            return IsOurs(name) ? PublishStatus.Deleted : PublishStatus.Edited;
        }
        if (Collides(name, current))
        {
            return PublishStatus.NameCollision;
        }
        if (after.Keys.Any(other => IsEitherIn(left: name, right: other)))
        {
            return PublishStatus.Failed;
        }

        var image = current[name].Single().Image;
        PublishStatus status;
        if (!isOnDisk)
        {
            status = PublishStatus.Added;
        }
        else if (text == image.Text)
        {
            return PublishStatus.Unchanged;
        }
        else if (IsOurs(name))
        {
            status = PublishStatus.Replaced;
        }
        else if (options.EditedFiles == EditedFiles.Overwrite)
        {
            status = PublishStatus.Overwritten;
        }
        else
        {
            return PublishStatus.Edited;
        }
        // Only a file that is copied is looked at.
        return files.ReadImage(image) == image.Text ? status : PublishStatus.Failed;
    }

    /// <summary>Whether several pages need the name, some of them maybe as a folder.</summary>
    private static bool Collides(string name, ILookup<string, ModelPage> current)
    {
        var isInFolder = current.Any(other => IsEitherIn(left: name, right: other.Key));
        return isInFolder || current[name].Count() > 1;
    }

    /// <summary>Whether the file has a text that a page had. None of them is empty.</summary>
    private bool IsOurs(string name) =>
        Recorded.Contains((name, OnDisk.GetValueOrDefault(key: name, defaultValue: string.Empty)));

    /// <summary>Whether one of the names would have to be a folder for the other.</summary>
    internal static bool IsEitherIn(string left, string right) =>
        IsIn(inner: left, outer: right) || IsIn(inner: right, outer: left);

    private static bool IsIn(string inner, string outer) => inner.StartsWith($"{outer}/", StringComparison.Ordinal);
}
