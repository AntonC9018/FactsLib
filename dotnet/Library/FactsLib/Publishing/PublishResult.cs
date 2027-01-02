using FactsLib.Native;

namespace FactsLib;

/// <summary>What <see cref="Partition.Publish" /> did with a file.</summary>
public enum PublishStatus
{
    /// <summary>It had the current content already.</summary>
    Unchanged = 0,

    /// <summary>It was missing, and was copied in.</summary>
    Added = 1,

    /// <summary>It had the content of an older version, or its name differed in case.</summary>
    Replaced = 2,

    /// <summary>The user edited it, and it has the current content now.</summary>
    Overwritten = 3,

    /// <summary>No current fact has it, so it was deleted.</summary>
    Deleted = 4,

    /// <summary>
    /// The user edited it, and it is still there. <see cref="PublishedFile.Facts" /> is empty if no current fact has it.
    /// </summary>
    Edited = 5,

    /// <summary>
    /// Several facts have files with this name, or it is a file of another partition or fact kind. None was published.
    /// </summary>
    NameCollision = 6,

    /// <summary>See <see cref="PublishedFile.Error" />. If there was an older copy, it is still there.</summary>
    Failed = 7,
}

/// <summary>
/// What a publish did. The facts of its files can be read until it is disposed, or the engine is.
/// </summary>
public sealed class PublishResult : IDisposable, IDataOwner
{
    private readonly FactsEngine _engine;
    private volatile bool _disposed;

    /// <param name="handle">Frees the result in native memory.</param>
    /// <param name="engine">What the facts came from.</param>
    internal PublishResult(PublishResultHandle handle, FactsEngine engine)
    {
        _engine = engine;
        var factsCode = NativeMethods.PublishResultFacts(handle, out var data);
        NativeCall.ThrowIfErrorCode(factsCode);
        var rowSets = new RowSets(new NativeData(data, owner: this, memory: handle), engine.Schema);
        var countCode = NativeMethods.PublishedFileCount(handle, out var count);
        NativeCall.ThrowIfErrorCode(countCode);
        var files = new PublishedFile[count];
        for (uint index = 0; index < count; index++)
        {
            files[index] = ReadFile(handle, rowSets, index);
        }
        Files = files;
    }

    /// <summary>
    /// The files that facts have or had, in the order of their paths. Files that the user added are not here.
    /// </summary>
    public IReadOnlyList<PublishedFile> Files { get; }

    private static PublishedFile ReadFile(PublishResultHandle handle, RowSets rowSets, uint index)
    {
        var fileCode = NativeMethods.GetPublishedFile(handle, index, out var file);
        NativeCall.ThrowIfErrorCode(fileCode);
        var facts = new Accessor[file.FactCount];
        for (uint factIndex = 0; factIndex < file.FactCount; factIndex++)
        {
            var code = NativeMethods.GetPublishedFact(handle, index: index, factIndex: factIndex, out var row);
            NativeCall.ThrowIfErrorCode(code);
            facts[factIndex] = rowSets.GetFact(row).ToFact();
        }
        var result = new PublishedFile(
            path: file.Path.ToString(),
            (PublishStatus) file.Status,
            new Freshness(file.Freshness),
            facts,
            file.Error.ToOptional());
        // The texts are in its memory.
        GC.KeepAlive(handle);
        return result;
    }

    /// <summary>Makes reading the facts an error. Their memory is freed once nothing refers to it.</summary>
    public void Dispose() => _disposed = true;

    void IDataOwner.ThrowIfClosed()
    {
        _engine.Calls.ThrowIfClosed();
        ObjectDisposedException.ThrowIf(_disposed, this);
    }
}

/// <summary>A file of an output folder.</summary>
public sealed class PublishedFile
{
    internal PublishedFile(
        string path,
        PublishStatus status,
        Freshness freshness,
        IReadOnlyList<Accessor> facts,
        OptionalPublishError error)
    {
        Path = path;
        Status = status;
        Freshness = freshness;
        Facts = facts;
        Error = error;
    }

    /// <summary>The path in the output folder, with <c>/</c> between its parts.</summary>
    public string Path { get; }

    /// <summary>What was done with it.</summary>
    public PublishStatus Status { get; }

    /// <summary>Whether something that its facts depend on changed since.</summary>
    public Freshness Freshness { get; }

    /// <summary>
    /// The current facts that have a file with this name: one, or none if it was deleted. There are several only if
    /// their names collide.
    /// </summary>
    public IReadOnlyList<Accessor> Facts { get; }

    /// <summary>
    /// Why it failed. A name collision can have an error too, if a file that must not stay could not be deleted.
    /// </summary>
    public OptionalPublishError Error { get; }

    /// <inheritdoc />
    public override string ToString() => $"{Status}: {Path}";
}
