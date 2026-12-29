namespace FactsLib;

/// <summary>A folder that the host declares, and gives a path to when it opens a partition.</summary>
internal interface IDeclaredFolder
{
    string Name { get; }

    /// <summary>Its position among the declared ones.</summary>
    int Index { get; }
}

/// <summary>The input folders or the output folders of a schema.</summary>
/// <param name="description">What they are, such as "Input folder".</param>
/// <param name="create">Makes a folder from its name and position.</param>
internal sealed class DeclaredFolders<TFolder>(string description, Func<string, int, TFolder> create)
    where TFolder : class, IDeclaredFolder
{
    private readonly List<TFolder> _folders = [];
    private readonly Dictionary<string, TFolder> _byName = new(StringComparer.Ordinal);

    internal IReadOnlyList<TFolder> All => _folders;

    internal TFolder? Find(string name) => _byName.GetValueOrDefault(name);

    internal TFolder Add(string name)
    {
        var folder = create(name, _folders.Count);
        _byName.Add(name, folder);
        _folders.Add(folder);
        return folder;
    }

    internal void EnsureOwned(TFolder folder, string paramName)
    {
        var isOwned = folder.Index < _folders.Count
            && ReferenceEquals(objA: _folders[folder.Index], objB: folder);
        if (!isOwned)
        {
            var message = $"{description} '{folder.Name}' does not belong to this engine.";
            throw new ArgumentException(message: message, paramName: paramName);
        }
    }

    /// <summary>Returns the path of each folder, or null for those that are not in <paramref name="paths" />.</summary>
    internal string?[] OrderPaths(Dictionary<TFolder, string> paths, string paramName)
    {
        var ordered = new string?[_folders.Count];
        foreach (var (folder, path) in paths)
        {
            EnsureOwned(folder, paramName);
            if (string.IsNullOrEmpty(path))
            {
                var message = $"{description} '{folder.Name}' path must not be null or empty.";
                throw new ArgumentException(message: message, paramName: paramName);
            }
            ordered[folder.Index] = path;
        }
        return ordered;
    }
}
