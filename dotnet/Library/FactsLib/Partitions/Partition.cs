using System.Linq.Expressions;
using FactsLib.Native;

namespace FactsLib;

/// <summary>Controls whether opening a partition requires it to exist, be new, or either.</summary>
public enum PartitionMode
{
    /// <summary>Open an existing partition, or fail if it does not exist.</summary>
    Open = 0,

    /// <summary>Create a new partition, or fail if it already exists.</summary>
    Create = 1,

    /// <summary>Open an existing partition, or create it if missing.</summary>
    OpenOrCreate = 2,
}

/// <summary>Options for opening a partition.</summary>
public sealed class PartitionOptions
{
    /// <summary>Whether the partition must already exist, be new, or either.</summary>
    public PartitionMode Mode { get; init; } = PartitionMode.Open;

    /// <summary>Maps declared input folders to paths on disk for this partition.</summary>
    public Dictionary<InputFolder, string> InputFolders { get; } = new();
}

/// <summary>An open partition of a <see cref="FactsEngine" />.</summary>
public sealed partial class Partition : IAsyncDisposable
{
    private readonly PartitionHandle _handle;
    private readonly FactsEngine _engine;

    internal Partition(PartitionHandle handle, FactsEngine engine)
    {
        _handle = handle;
        _engine = engine;
        Calls = new RunningCalls(owner: "partition", handle, engine.Calls);
    }

    internal FactsEngine Engine => _engine;

    internal RunningCalls Calls { get; }

    internal PartitionHandle RequireHandle()
    {
        Calls.ThrowIfClosed();
        return _handle;
    }

    /// <summary>
    /// Starts a run, which is one pass over the work. A partition has at most one open run. If the process of that one
    /// died, it is saved as interrupted, and its jobs are offered again.
    /// </summary>
    /// <exception cref="RunAlreadyOpenException">The partition has an open run. The exception names it.</exception>
    /// <exception cref="EngineFileException">The lock file of the partition could not be used.</exception>
    public async Task<Run> StartRun(CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        return await Calls.Run(
                nameof(StartRun),
                () =>
                {
                    var code = NativeMethods.RunStart(_handle, out var run, out var id, out var error);
                    NativeCall.ThrowIfError(code, in error);
                    return new Run(run, id, this);
                },
                ct)
            .ConfigureAwait(false);
    }

    /// <summary>Creates a new in-memory change set for this partition.</summary>
    public ChangeSet NewChangeSet()
    {
        using var running = Calls.Enter(nameof(NewChangeSet));
        NativeCall.ThrowIfError(
            NativeMethods.ChangeSetCreate(_handle, out var changes, out var error),
            in error);
        try
        {
            var engineHandle = _engine.RequireHandle();
            NativeCall.ThrowIfError(
                NativeMethods.BatchCreate(engineHandle, out var batch, out error),
                in error);
            return new ChangeSet(handle: changes, batch: batch, this);
        }
        catch
        {
            NativeMethods.ChangeSetFree(changes);
            throw;
        }
    }

    /// <summary>Reads metadata and computes the BLAKE3-256 hash of a file in an input folder.</summary>
    public async Task<FileContent> InputFile(InputFolder folder, string path, CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(folder);
        ArgumentNullException.ThrowIfNull(path);
        var handle = RequireHandle();
        _engine.Schema.EnsureInputFolderOwned(folder, nameof(folder));
        ct.ThrowIfCancellationRequested();

        return await Calls.Run(nameof(InputFile), () => InputFileSync(handle, folder, path, ct), ct)
            .ConfigureAwait(false);
    }

    private static unsafe FileContent InputFileSync(
        PartitionHandle handle,
        InputFolder folder,
        string path,
        CancellationToken ct)
    {
        using var cancel = NativeCancelScope.Create(ct);
        var folderBytes = NativeCall.ToUtf8Bytes(folder.Name);
        var pathBytes = NativeCall.ToUtf8Bytes(path);
        fixed (byte* folderPtr = folderBytes)
        {
            fixed (byte* pathPtr = pathBytes)
            {
                var folderText = NativeText.FromBytes(folderPtr, folderBytes.Length);
                var pathText = NativeText.FromBytes(pathPtr, pathBytes.Length);
                var code = NativeMethods.InputFile(
                    handle,
                    folder: folderText,
                    path: pathText,
                    alwaysHash: true,
                    cancel.Handle,
                    file: out var file,
                    error: out var error);
                NativeCall.ThrowIfError(code, in error, ct);
                DateTimeOffset modifiedAt;
                try
                {
                    modifiedAt = PropertyCodec.FromUnixTicks(file.ModifiedAt.Ticks);
                }
                catch (ValueDoesNotFitException ex)
                {
                    var message = $"Input file modification time is out of range for DateTimeOffset: {ex.Message}";
                    throw new InputFileException(message: message, path: path, osErrorCode: null);
                }
                var hash = new Hash<byte[]>(in file.Hash);
                return new FileContent(folder, path, file.Size, modifiedAt, hash);
            }
        }
    }

    /// <summary>Finds all current facts of kind <typeparamref name="TFact" />.</summary>
    public QueryResult<Accessor<TFact>> QueryAllCurrent<TFact>(CancellationToken ct)
        where TFact : notnull
    {
        var kind = _engine.Schema.RequireKindByType(typeof(TFact));
        return NewResult<TFact>(nameof(QueryAllCurrent), kind, filterNode: null, residual: null, ct);
    }

    // A filter is either a lambda or built from property ids; both are wanted.
#pragma warning disable CR1001
    /// <summary>Finds current facts of kind <typeparamref name="TFact" /> matching <paramref name="filter" />.</summary>
    public QueryResult<Accessor<TFact>> QueryCurrent<TFact>(Filter<TFact> filter, CancellationToken ct)
        where TFact : notnull
    {
        var kind = _engine.Schema.RequireKindByType(typeof(TFact));
        var node = filter.RequireFor(kind);
        return NewResult<TFact>(nameof(QueryCurrent), kind, node, residual: null, ct);
    }

    /// <summary>Finds current facts of kind <typeparamref name="TFact" /> matching the predicate.</summary>
    public QueryResult<Accessor<TFact>> QueryCurrent<TFact>(
        Expression<Func<TFact, bool>> filter,
        CancellationToken ct) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(filter);
        var kind = _engine.Schema.RequireKindByType(typeof(TFact));
        var compiled = LambdaFilterCompiler.Compile(kind, filter);
        return NewResult(nameof(QueryCurrent), kind, compiled.Pushable, compiled.Residual, ct);
    }
#pragma warning restore CR1001

    /// <summary>Finds all current facts of an untyped <paramref name="kind" />.</summary>
    public QueryResult<Accessor> QueryAllCurrent(FactKind kind, CancellationToken ct)
    {
        var schema = _engine.Schema.RequireOwned(kind, nameof(kind));
        return NewResult(nameof(QueryAllCurrent), schema, filterNode: null, ct);
    }

    /// <summary>Finds current facts of an untyped <paramref name="kind" /> matching <paramref name="filter" />.</summary>
    public QueryResult<Accessor> QueryCurrent(FactKind kind, Filter filter, CancellationToken ct)
    {
        var schema = _engine.Schema.RequireOwned(kind, nameof(kind));
        var node = filter.RequireFor(schema);
        return NewResult(nameof(QueryCurrent), schema, node, ct);
    }

    private QueryResult<Accessor<TFact>> NewResult<TFact>(
        string name,
        KindSchema kind,
        FilterNode? filterNode,
        Func<Accessor<TFact>, bool>? residual,
        CancellationToken ct) where TFact : notnull
    {
        return new QueryResult<Accessor<TFact>>(
            new QueryPages(name, this, NativeMethods.QueryCurrent, kind, filterNode),
            readRow: static (page, row) => new RowLocation(page.Facts, row).ToFact<TFact>(),
            residual,
            ct);
    }

    private QueryResult<Accessor> NewResult(
        string name,
        KindSchema kind,
        FilterNode? filterNode,
        CancellationToken ct)
    {
        return new QueryResult<Accessor>(
            new QueryPages(name, this, NativeMethods.QueryCurrent, kind, filterNode),
            readRow: static (page, row) => new RowLocation(page.Facts, row).ToFact(),
            filter: null,
            ct);
    }

    /// <summary>
    /// Closes this partition and what was opened from it. An open run is cancelled. Results of queries stay readable.
    /// </summary>
    /// <exception cref="InvalidOperationException">
    /// A call on the partition, or on something that came from it, was not awaited. It was stopped, and the
    /// partition is closed. A save changed nothing, unless it was already committing. Its task tells which.
    /// </exception>
    /// <exception cref="DatabaseException">
    /// An open run could not be cancelled. The partition is closed anyway, and the run counts as interrupted once
    /// another one starts.
    /// </exception>
    public ValueTask DisposeAsync() => Calls.Close();
}
