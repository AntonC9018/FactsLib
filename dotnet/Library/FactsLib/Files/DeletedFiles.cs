using FactsLib.Native;

namespace FactsLib;

/// <summary>What <see cref="FactsEngine.DeleteUnusedFiles" /> did. It counts files and not their folders.</summary>
public sealed class DeletedFiles
{
    private DeletedFiles(in NativeDeletedFileCounts counts, NotDeletedFile[] notDeleted)
    {
        DeletedCount = checked((int) counts.DeletedCount);
        DeletedBytes = checked((long) counts.DeletedBytes);
        NotDeleted = notDeleted;
    }

    /// <summary>How many files were deleted.</summary>
    public int DeletedCount { get; }

    /// <summary>How large they were together.</summary>
    public long DeletedBytes { get; }

    /// <summary>What could not be deleted. The next cleanup tries it again.</summary>
    public IReadOnlyList<NotDeletedFile> NotDeleted { get; }

    internal static DeletedFiles Read(DeletedFilesHandle handle)
    {
        var countsCode = NativeMethods.DeletedFileCounts(handle, out var counts);
        NativeCall.ThrowIfErrorCode(countsCode);
        var notDeleted = new NotDeletedFile[counts.NotDeletedCount];
        for (uint index = 0; index < notDeleted.Length; index++)
        {
            var code = NativeMethods.GetNotDeletedFile(handle, index, out var file);
            NativeCall.ThrowIfErrorCode(code);
            notDeleted[index] = new NotDeletedFile(
                path: file.FullPath.ToString(),
                error: file.Message.ToString(),
                file.OsErrorCode);
        }
        // The texts are in its memory.
        GC.KeepAlive(handle);
        return new DeletedFiles(in counts, notDeleted);
    }
}

/// <summary>
/// An unused file that is still there, for example because a program has it open. It can also be a folder that could
/// not be read, and may have unused files.
/// </summary>
public sealed class NotDeletedFile
{
    internal NotDeletedFile(string path, string error, OptionalOsErrorCode osErrorCode)
    {
        Path = path;
        Error = error;
        OsErrorCode = osErrorCode;
    }

    /// <summary>The full path.</summary>
    public string Path { get; }

    /// <summary>Why it could not be deleted.</summary>
    public string Error { get; }

    /// <summary>The code of that error.</summary>
    public OptionalOsErrorCode OsErrorCode { get; }

    /// <inheritdoc />
    public override string ToString() => $"{Path}: {Error}";
}
