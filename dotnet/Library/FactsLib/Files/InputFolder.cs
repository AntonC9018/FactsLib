namespace FactsLib;

/// <summary>A declared root folder for input files.</summary>
public sealed class InputFolder : IDeclaredFolder
{
    internal InputFolder(string name, int index)
    {
        Name = name;
        Index = index;
    }

    /// <summary>The declared name of this input folder.</summary>
    public string Name { get; }

    internal int Index { get; }

    int IDeclaredFolder.Index => Index;
}
