namespace FactsLib;

/// <summary>How <see cref="Partition.InputFile(InputFolder, string, InputFileOptions, CancellationToken)" /> reads a file.</summary>
public sealed class InputFileOptions
{
    /// <summary>
    /// When to hash the file if a current fact has it. By default, the hash of that fact is used as long as the size
    /// and time are the same.
    /// </summary>
    public FileHashing Hashing { get; init; }
}

/// <summary>How <see cref="Partition.QueryChangedFiles" /> compares files.</summary>
public sealed class ChangedFilesOptions
{
    /// <summary>
    /// When to hash a file. By default, a file with the recorded size and time counts as unchanged.
    /// </summary>
    public FileHashing Hashing { get; init; }
}
