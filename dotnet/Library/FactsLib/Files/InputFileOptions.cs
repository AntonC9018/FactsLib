namespace FactsLib;

/// <summary>How <see cref="Partition.InputFile(InputFolder, string, InputFileOptions, CancellationToken)" /> reads a file.</summary>
public sealed class InputFileOptions
{
    /// <summary>
    /// Whether to hash the file even if a current fact has it with the same size and time. By default, the hash of
    /// that fact is used then.
    /// </summary>
    public bool AlwaysHash { get; init; }
}

/// <summary>How <see cref="Partition.QueryChangedFiles" /> compares files.</summary>
public sealed class ChangedFilesOptions
{
    /// <summary>
    /// Whether to hash every file. By default, a file with the recorded size and time counts as unchanged.
    /// </summary>
    public bool AlwaysHash { get; init; }
}
