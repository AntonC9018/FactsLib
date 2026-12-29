using FactsLib.Native;

namespace FactsLib;

/// <summary>
/// A declared folder for the user, which <see cref="Partition.Publish" /> fills with the files of facts. Each
/// partition has its own path for it.
/// </summary>
public sealed class OutputFolder : IDeclaredFolder
{
    internal OutputFolder(string name, int index)
    {
        Name = name;
        Index = index;
    }

    /// <summary>The declared name of this output folder.</summary>
    public string Name { get; }

    internal int Index { get; }

    int IDeclaredFolder.Index => Index;

    internal NativeOutputFolderId NativeId => new((uint) Index);

    /// <summary>The properties with the files that are published to it.</summary>
    internal List<PropertySchema> Files { get; } = [];
}
