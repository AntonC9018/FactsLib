using FactsLib.Native;

namespace FactsLib;

/// <summary>Metadata and content hash of a file stored in a fact.</summary>
/// <remarks>
/// It comes from <see cref="Partition.InputFile(InputFolder, string, CancellationToken)" />, from
/// <see cref="FactFileWriter.Complete" />, or from a fact. Two are equal if all their public properties are.
/// </remarks>
public sealed record FactFile
{
    private readonly FileOrigin _origin;

    /// <param name="folder">The input folder, or null for a file that a job or change set wrote.</param>
    /// <param name="path">The path in the folder, or the name that the file was created with.</param>
    /// <param name="size">The size in bytes.</param>
    /// <param name="modifiedAt">When it last changed.</param>
    /// <param name="hash">The hash of its content.</param>
    /// <param name="origin">What else the engine knows about it.</param>
    /// <param name="fullPath">The path on disk, or empty if the input folder is not configured.</param>
    internal FactFile(
        InputFolder? folder,
        string path,
        long size,
        DateTimeOffset modifiedAt,
        Hash<byte[]> hash,
        FileOrigin origin,
        string fullPath)
    {
        Folder = folder;
        Path = path;
        Size = size;
        ModifiedAt = modifiedAt;
        Hash = hash;
        _origin = origin;
        FullPath = fullPath;
    }

    /// <summary>The declared input folder, or <c>null</c> for a file written by a job or a change set.</summary>
    public InputFolder? Folder { get; }

    /// <summary>
    /// The file path relative to <see cref="Folder" />, or the name that a job or change set created the file with.
    /// </summary>
    public string Path { get; }

    /// <summary>The file size in bytes.</summary>
    public long Size { get; }

    /// <summary>The file's last modification time in UTC.</summary>
    public DateTimeOffset ModifiedAt { get; }

    /// <summary>The BLAKE3-256 hash of the file's contents.</summary>
    public Hash<byte[]> Hash { get; }

    /// <summary>The path on disk, or empty if the input folder is not configured.</summary>
    internal string FullPath { get; }

    /// <summary>Opens the file for reading.</summary>
    /// <remarks>
    /// This does not check that the file still has the content that was recorded.
    /// <see cref="Partition.QueryChangedFiles(ChangedFilesOptions, CancellationToken)" /> does.
    /// </remarks>
    /// <exception cref="InputFileException">The partition was opened without a path for the input folder.</exception>
    /// <exception cref="IOException">The file could not be opened, for example because it was deleted.</exception>
    public Stream OpenRead()
    {
        if (FullPath.Length == 0)
        {
            throw new InputFileException(
                message: "The partition was opened without a path for the input folder of the file.",
                path: Path,
                osErrorCode: OptionalOsErrorCode.Null);
        }
        var options = new FileStreamOptions
        {
            Mode = FileMode.Open,
            Access = FileAccess.Read,
            Share = FileShare.Read | FileShare.Delete,
            Options = FileOptions.Asynchronous | FileOptions.SequentialScan,
        };
        return new FileStream(FullPath, options);
    }

    /// <summary>Whether all public properties are equal.</summary>
    public bool Equals(FactFile? other)
    {
        if (other is null)
        {
            return false;
        }
        if (!ReferenceEquals(objA: Folder, objB: other.Folder))
        {
            return false;
        }
        if (Path != other.Path || Size != other.Size)
        {
            return false;
        }
        if (ModifiedAt != other.ModifiedAt)
        {
            return false;
        }
        if (Hash != other.Hash)
        {
            return false;
        }
        return true;
    }

    /// <inheritdoc />
    public override int GetHashCode() => HashCode.Combine(Folder, Path, Size, ModifiedAt, Hash);

    /// <summary>Copies what the engine returned.</summary>
    internal static FactFile FromNative(in NativeFileData data, SchemaModel schema)
    {
        var file = data.File;
        var path = data.Path.ToString();
        var modifiedAt = PropertyCodec.FromUnixTicks(file.ModifiedAt.Ticks);
        var origin = FileOrigin.FromNative(in file);
        var fullPath = data.FullPath.ToString();
        return new FactFile(
            data.GetInputFolder(schema),
            path: path,
            file.Size,
            modifiedAt,
            data.ContentHash,
            origin,
            fullPath: fullPath);
    }

    internal NativeFile ToNative()
    {
        return new NativeFile
        {
            Size = Size,
            ModifiedAt = new NativeTimestamp(PropertyCodec.ToUnixTicks(ModifiedAt)),
            Hash = Hash.ToNative(),
            Source = _origin.Source,
            WrittenBy = _origin.WrittenBy,
            Index = _origin.Index,
            Flags = _origin.Flags,
        };
    }
}

/// <summary>What only the engine uses of a file. The default is an input file.</summary>
/// <param name="Source">Whether it is an input file, or what wrote it.</param>
/// <param name="WrittenBy">The number of the attempt or change set that wrote it.</param>
/// <param name="Index">Which of the files of that attempt or change set it is.</param>
/// <param name="Flags">Whether its size and time are not enough to tell that it did not change.</param>
internal readonly record struct FileOrigin(
    FactsFileSource Source,
    long WrittenBy,
    uint Index,
    FactsFileFlags Flags)
{
    internal static FileOrigin FromNative(in NativeFile file) =>
        new(file.Source, WrittenBy: file.WrittenBy, Index: file.Index, file.Flags);
}
