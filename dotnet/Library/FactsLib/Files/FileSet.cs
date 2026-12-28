namespace FactsLib;

/// <summary>
/// The files of a <see cref="ChangeSet" />, which its manual entries can have. Disposing the change set deletes those
/// that no saved entry has. No more files can be added after that, or after <see cref="ChangeSet.Save" />.
/// </summary>
public sealed class FileSet
{
    private readonly ChangeSet _changes;

    internal FileSet(ChangeSet changes)
    {
        _changes = changes;
    }

    /// <summary>Creates a file. Like <see cref="File.Create(string)" />, this only waits for the disk.</summary>
    /// <param name="name">
    /// The name, which can have folders, such as <c>pages/1.png</c>. It must be allowed on every system. Several files
    /// can have the same.
    /// </param>
    /// <exception cref="ArgumentException">A system does not allow the name.</exception>
    /// <exception cref="ObjectDisposedException">The change set was disposed.</exception>
    /// <exception cref="EngineFileException">The file could not be created.</exception>
    public FactFileWriter CreateFile(string name) => _changes.CreateFile(name);

    /// <summary>
    /// Copies the file of a fact. Where the file system can, the copy shares its content with the original.
    /// </summary>
    /// <param name="file">The file to copy.</param>
    /// <param name="name">The name of the copy, as for <see cref="CreateFile" />.</param>
    /// <param name="ct">Stops copying. Only on Linux can this stop in the middle of a file.</param>
    /// <exception cref="ArgumentException">A system does not allow the name.</exception>
    /// <exception cref="ObjectDisposedException">The change set was disposed.</exception>
    /// <exception cref="InputFileException">The partition was opened without a path for the input folder.</exception>
    /// <exception cref="EngineFileException">
    /// The file could not be copied, or does not have the content that was recorded.
    /// </exception>
    public Task<FactFile> CopyFile(FactFile file, string name, CancellationToken ct) =>
        _changes.CopyFile(file, name, ct);
}
