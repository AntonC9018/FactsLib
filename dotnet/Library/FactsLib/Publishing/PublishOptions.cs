namespace FactsLib;

/// <summary>What to do with files of an output folder that the user edited.</summary>
public enum EditedFiles
{
    /// <summary>Leave them, and report them.</summary>
    Keep,

    /// <summary>Replace those that a current fact has. The others stay.</summary>
    Overwrite,
}

/// <summary>How <see cref="Partition.Publish" /> works.</summary>
public sealed class PublishOptions
{
    /// <summary>What to do with files that the user edited.</summary>
    public EditedFiles EditedFiles { get; init; }

    /// <summary>
    /// When to hash a file. By default, one with the recorded size and time counts as unchanged, both in the output
    /// folder and among the files of the engine.
    /// </summary>
    public FileHashing Hashing { get; init; }

    /// <summary>Whether to return what would happen without changing anything.</summary>
    public bool DryRun { get; init; }
}
