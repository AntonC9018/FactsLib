using FactsLib.Native;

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

    /// <summary>
    /// Is told how many files were checked, while the results are enumerated. Enumerating them again does not
    /// report again. It is called directly, so it must be fast. If it throws, so does the enumeration.
    /// </summary>
    public IProgress<FileCheckProgress>? Progress { get; init; }
}

/// <summary>How far <see cref="Partition.QueryChangedFiles" /> is. A file that several facts have counts once.</summary>
public readonly record struct FileCheckProgress
{
    internal FileCheckProgress(in NativeFileCheckProgress progress)
    {
        CheckedCount = checked((int) progress.CheckedCount);
        TotalCount = checked((int) progress.TotalCount);
    }

    /// <summary>How many files were checked.</summary>
    public int CheckedCount { get; }

    /// <summary>
    /// How many files there were before the first one was checked. If facts are saved meanwhile,
    /// <see cref="CheckedCount" /> can end above or below it.
    /// </summary>
    public int TotalCount { get; }
}
