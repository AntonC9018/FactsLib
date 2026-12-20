namespace FactsLib;

/// <summary>Metadata and content hash of a file stored in a fact.</summary>
public sealed record FileContent
{
    internal FileContent(
        InputFolder? folder,
        string path,
        long size,
        DateTimeOffset modifiedAt,
        Hash<byte[]> hash)
    {
        Folder = folder;
        Path = path;
        Size = size;
        ModifiedAt = modifiedAt;
        Hash = hash;
    }

    /// <summary>The declared input folder, or <c>null</c> for a file written by a job.</summary>
    public InputFolder? Folder { get; }

    /// <summary>The file path relative to <see cref="Folder" />.</summary>
    public string Path { get; }

    /// <summary>The file size in bytes.</summary>
    public long Size { get; }

    /// <summary>The file's last modification time in UTC.</summary>
    public DateTimeOffset ModifiedAt { get; }

    /// <summary>The BLAKE3-256 hash of the file's contents.</summary>
    public Hash<byte[]> Hash { get; }
}
