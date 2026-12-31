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

    /// <summary>
    /// Maps declared output folders to paths on disk for this partition. Publishing creates missing ones. They can
    /// neither be in another folder that the engine uses nor have one in them.
    /// </summary>
    public Dictionary<OutputFolder, string> OutputFolders { get; } = new();
}

/// <summary>An open partition of a <see cref="FactsEngine" />.</summary>
public sealed partial class Partition : IAsyncDisposable
{
    private readonly PartitionHandle _handle;
    private readonly FactsEngine _engine;
    /// <summary>The paths of the input folders, or null for those that the host did not give.</summary>
    private readonly string?[] _folderPaths;

    internal Partition(PartitionHandle handle, FactsEngine engine, string?[] folderPaths)
    {
        _handle = handle;
        _engine = engine;
        _folderPaths = folderPaths;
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

    /// <summary>
    /// Reads the size, time and BLAKE3-256 hash of a file in an input folder. If a current fact has the file with the
    /// same size and time, the hash comes from that fact.
    /// </summary>
    public Task<FactFile> InputFile(InputFolder folder, string path, CancellationToken ct) =>
        InputFile(folder, path, new InputFileOptions(), ct);

    /// <summary>Reads the size, time and BLAKE3-256 hash of a file in an input folder.</summary>
    public async Task<FactFile> InputFile(
        InputFolder folder,
        string path,
        InputFileOptions options,
        CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(folder);
        ArgumentNullException.ThrowIfNull(path);
        ArgumentNullException.ThrowIfNull(options);
        var handle = RequireHandle();
        _engine.Schema.InputFolders.EnsureOwned(folder, nameof(folder));
        ct.ThrowIfCancellationRequested();

        return await Calls.Run(nameof(InputFile), () => InputFileSync(handle, folder, path, options, ct), ct)
            .ConfigureAwait(false);
    }

    private unsafe FactFile InputFileSync(
        PartitionHandle handle,
        InputFolder folder,
        string path,
        InputFileOptions options,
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
                var nativeOptions = new NativeInputFileOptions
                {
                    Hashing = (FactsFileHashing) options.Hashing,
                };
                var code = NativeMethods.InputFile(
                    handle,
                    folder: folderText,
                    path: pathText,
                    in nativeOptions,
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
                    throw new InputFileException(message: message, path: path, osErrorCode: OptionalOsErrorCode.Null);
                }
                var hash = new Hash<byte[]>(in file.Hash);
                // The engine returned the file, so it has a path for the folder.
                var fullPath = Path.Join(path1: _folderPaths[folder.Index], path2: path);
                return new FactFile(
                    folder,
                    path: path,
                    file.Size,
                    modifiedAt,
                    hash,
                    FileOrigin.FromNative(in file),
                    fullPath: fullPath);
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

    /// <summary>Finds current facts of kind <typeparamref name="TFact" /> matching a generated filter.</summary>
    public QueryResult<Accessor<TFact>> QueryCurrent<TFact, TValues>(
        Filter<TFact, TValues> filter,
        CancellationToken ct) where TFact : notnull
    {
        var kind = _engine.Schema.RequireKindByType(typeof(TFact));
        return NewResult<TFact>(nameof(QueryCurrent), kind, filter.ToNode(), residual: null, ct);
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
        return NewResult(
            name,
            NativeMethods.QueryCurrent,
            kind,
            filterNode,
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
        return NewResult(
            name,
            NativeMethods.QueryCurrent,
            kind,
            filterNode,
            readRow: static (page, row) => new RowLocation(page.Facts, row).ToFact(),
            residual: null,
            ct);
    }

    /// <param name="name">The method that the host called.</param>
    /// <param name="open">Opens the query in the engine.</param>
    /// <param name="kind">The kind of the facts.</param>
    /// <param name="filter">What the engine checks, or null for all facts of the kind.</param>
    /// <param name="readRow">Makes the result from its row.</param>
    /// <param name="residual">What the engine could not check. Null accepts every row.</param>
    /// <param name="ct">Stops reading.</param>
#pragma warning disable CR1000 // Every query of facts needs all of these.
    private QueryResult<T> NewResult<T>(
        string name,
        OpenFactQuery open,
        KindSchema kind,
        FilterNode? filter,
        Func<QueryPage, uint, T> readRow,
        Func<T, bool>? residual,
        CancellationToken ct)
#pragma warning restore CR1000
    {
        var pages = new QueryPages<T>(name, this, Open, Read);
        return new QueryResult<T>(pages, residual, ct);

        FactsErrorCode Open(PartitionHandle partition, out nint query, out NativeError error)
        {
            if (filter is null)
            {
                return open(partition, kind.NativeId, filter: 0, query: out query, out error);
            }
            var compiled = FilterCompiler.Compile(_engine.RequireHandle(), kind, filter);
            try
            {
                return open(partition, kind.NativeId, filter: compiled, query: out query, out error);
            }
            finally
            {
                NativeMethods.FilterFree(compiled);
            }
        }

        ResultPage<T> Read(NativeData data)
        {
            var page = new QueryPage(data, kind);
            return new ResultPage<T>(page.GetRowCount(), row => readRow(page, row));
        }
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
