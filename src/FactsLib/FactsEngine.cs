using System.Linq.Expressions;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using FactsLib.Native;

namespace FactsLib;

/// <summary>An open FactsLib database engine.</summary>
public sealed class FactsEngine : IAsyncDisposable
{
    private readonly EngineHandle _handle;
    private bool _needsMigration;

    internal FactsEngine(EngineHandle handle, SchemaModel schema, bool needsMigration)
    {
        _handle = handle;
        Calls = new RunningCalls(owner: "engine", handle);
        Schema = schema;
        _needsMigration = needsMigration;
    }

    internal SchemaModel Schema { get; }

    internal RunningCalls Calls { get; }

    internal EngineHandle RequireHandle()
    {
        Calls.ThrowIfClosed();
        return _handle;
    }

    /// <summary>Whether the database schema must be migrated before use.</summary>
    public bool NeedsMigration
    {
        get
        {
            Calls.ThrowIfClosed();
            return Volatile.Read(ref _needsMigration);
        }
    }

    /// <summary>Migrates the database to match the schema this engine was opened with.</summary>
    public async Task Migrate(CancellationToken ct)
    {
        var handle = RequireHandle();
        ct.ThrowIfCancellationRequested();

        await Calls.Run(
                nameof(Migrate),
                () =>
                {
                    NativeCall.ThrowIfError(NativeMethods.Migrate(handle, out var error), in error);
                    Volatile.Write(location: ref _needsMigration, value: false);
                },
                ct)
            .ConfigureAwait(false);
    }

    /// <summary>Opens a partition using a typed partition key.</summary>
    public async Task<Partition> OpenPartition<TKey>(
        PartitionKey<TKey> declared,
        TKey key,
        PartitionOptions options,
        CancellationToken ct) where TKey : notnull
    {
        ArgumentNullException.ThrowIfNull(key);
        ArgumentNullException.ThrowIfNull(options);
        ct.ThrowIfCancellationRequested();

        Calls.ThrowIfClosed();
        var pkSchema = declared.Schema;
        if (pkSchema is null)
        {
            throw new ArgumentException(message: "PartitionKey is not initialized.", paramName: nameof(declared));
        }
        if (!ReferenceEquals(objA: pkSchema.OwnerSchema, objB: Schema))
        {
            throw new ArgumentException(message: "PartitionKey does not belong to this engine.", paramName: nameof(declared));
        }

        // This runs the host's code, so the call does not count yet. If that code disposes the engine and waits for
        // it, it would otherwise wait for itself.
        var buffer = new FactRowBuffer(pkSchema);
        pkSchema.WritePartitionKey(key, buffer);
        return await OpenPartitionCore(buffer, options, ct)
            .ConfigureAwait(false);
    }

    /// <summary>Opens a partition using an untyped partition key builder.</summary>
    public async Task<Partition> OpenPartition(
        PartitionKeyBuilder key,
        PartitionOptions options,
        CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(key);
        ArgumentNullException.ThrowIfNull(options);
        ct.ThrowIfCancellationRequested();

        Calls.ThrowIfClosed();
        if (!ReferenceEquals(objA: key.Schema.OwnerSchema, objB: Schema))
        {
            throw new ArgumentException(message: "PartitionKeyBuilder does not belong to this engine.", paramName: nameof(key));
        }

        return await OpenPartitionCore(key.Buffer.Clone(), options, ct)
            .ConfigureAwait(false);
    }

    private async Task<Partition> OpenPartitionCore(
        FactRowBuffer keyBuffer,
        PartitionOptions options,
        CancellationToken ct)
    {
        var folderPaths = new string?[Schema.InputFolders.Count];
        foreach (var (folder, path) in options.InputFolders)
        {
            Schema.EnsureInputFolderOwned(folder, nameof(options));
            if (string.IsNullOrEmpty(path))
            {
                var message = $"Input folder '{folder.Name}' path must not be null or empty.";
                throw new ArgumentException(message: message, paramName: nameof(options));
            }
            folderPaths[folder.Index] = path;
        }

        return await Calls.Run(
                nameof(OpenPartition),
                () => OpenPartitionSync(keyBuffer, options.Mode, folderPaths, ct),
                ct)
            .ConfigureAwait(false);
    }

    private unsafe Partition OpenPartitionSync(
        FactRowBuffer keyBuffer,
        PartitionMode mode,
        string?[] folderPaths,
        CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        NativeCall.ThrowIfError(NativeMethods.BatchCreate(_handle, out var batch, out var error), in error);
        try
        {
            keyBuffer.WritePartitionKeyToBatch(batch);

            var count = folderPaths.Length;
            var folderBytes = new byte[count][];
            for (var i = 0; i < count; i++)
            {
                folderBytes[i] = NativeCall.ToUtf8Bytes(folderPaths[i]);
            }

            var nativeTexts = new NativeText[count];
            var handles = new GCHandle[count];
            try
            {
                for (var i = 0; i < count; i++)
                {
                    if (folderBytes[i].Length > 0)
                    {
                        handles[i] = GCHandle.Alloc(folderBytes[i], GCHandleType.Pinned);
                        nativeTexts[i] = NativeText.FromBytes(
                            (byte*) handles[i].AddrOfPinnedObject(),
                            folderBytes[i].Length);
                    }
                    else
                    {
                        nativeTexts[i] = NativeText.Empty;
                    }
                }

                fixed (NativeText* foldersPtr = nativeTexts)
                {
                    NativeText* ptr = null;
                    if (count > 0)
                    {
                        ptr = foldersPtr;
                    }
                    var code = NativeMethods.PartitionOpen(
                        _handle,
                        key: batch,
                        mode: (FactsPartitionMode) mode,
                        folders: ptr,
                        folderCount: (uint) count,
                        out var partitionHandle,
                        out error);
                    NativeCall.ThrowIfError(code, in error);
                    return new Partition(partitionHandle, this);
                }
            }
            finally
            {
                for (var i = 0; i < count; i++)
                {
                    if (handles[i].IsAllocated)
                    {
                        handles[i].Free();
                    }
                }
            }
        }
        finally
        {
            NativeMethods.BatchFree(batch);
        }
    }

    /// <summary>
    /// Closes this engine and everything that came from it, including query results. Values copied with
    /// <c>GetValue()</c> keep working.
    /// </summary>
    /// <exception cref="InvalidOperationException">
    /// A call on the engine, or on something that came from it, was not awaited. It was stopped, and the engine
    /// is closed. A save changed nothing, unless it was already committing. Its task tells which.
    /// </exception>
    public ValueTask DisposeAsync() => Calls.Close();
}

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
public sealed class Partition : IAsyncDisposable
{
    private const uint QueryPageSize = 256;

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
                    alwaysHash: 1,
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
                    throw new InputFileException(message: message, path: path);
                }
                var hash = new Hash<byte[]>(in file.Hash);
                return new FileContent(folder, path, file.Size, modifiedAt, hash);
            }
        }
    }

    /// <summary>Streams all current facts of kind <typeparamref name="TFact" />.</summary>
    public IAsyncEnumerable<Accessor<TFact>> QueryAllCurrent<TFact>(CancellationToken ct)
        where TFact : notnull
    {
        var kind = _engine.Schema.RequireKindByType(typeof(TFact));
        return StreamTyped<TFact>(nameof(QueryAllCurrent), kind, filterNode: null, residual: null, ct);
    }

    // A filter is either a lambda or built from property ids; both are wanted.
#pragma warning disable CR1001
    /// <summary>Streams current facts of kind <typeparamref name="TFact" /> matching <paramref name="filter" />.</summary>
    public IAsyncEnumerable<Accessor<TFact>> QueryCurrent<TFact>(Filter<TFact> filter, CancellationToken ct)
        where TFact : notnull
    {
        var kind = _engine.Schema.RequireKindByType(typeof(TFact));
        var node = filter.RequireFor(kind);
        return StreamTyped<TFact>(nameof(QueryCurrent), kind, node, residual: null, ct);
    }

    /// <summary>Streams current facts of kind <typeparamref name="TFact" /> matching the predicate.</summary>
    public IAsyncEnumerable<Accessor<TFact>> QueryCurrent<TFact>(
        Expression<Func<TFact, bool>> filter,
        CancellationToken ct) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(filter);
        var kind = _engine.Schema.RequireKindByType(typeof(TFact));
        var compiled = LambdaFilterCompiler.Compile(kind, filter);
        return StreamTyped(nameof(QueryCurrent), kind, compiled.Pushable, compiled.Residual, ct);
    }
#pragma warning restore CR1001

    /// <summary>Streams all current facts of an untyped <paramref name="kind" />.</summary>
    public IAsyncEnumerable<Accessor> QueryAllCurrent(FactKind kind, CancellationToken ct)
    {
        var schema = _engine.Schema.RequireOwned(kind, nameof(kind));
        return StreamUntyped(nameof(QueryAllCurrent), schema, filterNode: null, ct);
    }

    /// <summary>Streams current facts of an untyped <paramref name="kind" /> matching <paramref name="filter" />.</summary>
    public IAsyncEnumerable<Accessor> QueryCurrent(FactKind kind, Filter filter, CancellationToken ct)
    {
        var schema = _engine.Schema.RequireOwned(kind, nameof(kind));
        var node = filter.RequireFor(schema);
        return StreamUntyped(nameof(QueryCurrent), schema, node, ct);
    }

    private async IAsyncEnumerable<Accessor<TFact>> StreamTyped<TFact>(
        string name,
        KindSchema kind,
        FilterNode? filterNode,
        Func<Accessor<TFact>, bool>? residual,
        [EnumeratorCancellation] CancellationToken ct) where TFact : notnull
    {
        var pages = StreamPages(name, kind, filterNode, ct);
        await foreach (var page in pages.ConfigureAwait(false))
        {
            var rowCount = page.GetRowCount();
            for (uint row = 0; row < rowCount; row++)
            {
                ct.ThrowIfCancellationRequested();
                Calls.ThrowIfClosed();
                var accessor = new Accessor<TFact>(page, row: row, property: 0, AccessorKind.Fact);
                if (residual is null || residual(accessor))
                {
                    yield return accessor;
                }
            }
        }
    }

    private async IAsyncEnumerable<Accessor> StreamUntyped(
        string name,
        KindSchema kind,
        FilterNode? filterNode,
        [EnumeratorCancellation] CancellationToken ct)
    {
        var pages = StreamPages(name, kind, filterNode, ct);
        await foreach (var page in pages.ConfigureAwait(false))
        {
            var rowCount = page.GetRowCount();
            for (uint row = 0; row < rowCount; row++)
            {
                ct.ThrowIfCancellationRequested();
                Calls.ThrowIfClosed();
                yield return new Accessor(page, row);
            }
        }
    }

    // Each page is a call of its own, named after the method that the host called.
    private async IAsyncEnumerable<DataPage> StreamPages(
        string name,
        KindSchema kind,
        FilterNode? filterNode,
        [EnumeratorCancellation] CancellationToken ct)
    {
        var partitionHandle = RequireHandle();
        var engineHandle = _engine.RequireHandle();
        ct.ThrowIfCancellationRequested();

        QueryHandle? nativeQuery = null;
        try
        {
            while (true)
            {
                ct.ThrowIfCancellationRequested();

                var page = await Calls.Run(
                        name,
                        () =>
                        {
                            nativeQuery ??= OpenQuery(engineHandle, partitionHandle, kind, filterNode);
                            var next = FetchNextPage(nativeQuery, kind, ct);
                            if (next is null)
                            {
                                // Here it still belongs to the call that the host awaits.
                                nativeQuery.Dispose();
                                nativeQuery = null;
                            }
                            return next;
                        },
                        ct)
                    .ConfigureAwait(false);
                if (page is null)
                {
                    break;
                }
                yield return page;
            }
        }
        finally
        {
            if (nativeQuery is not null)
            {
                await Task.Run(nativeQuery.Dispose)
                    .ConfigureAwait(false);
            }
        }
    }

    private static QueryHandle OpenQuery(
        EngineHandle engineHandle,
        PartitionHandle partitionHandle,
        KindSchema kind,
        FilterNode? filterNode)
    {
        nint filterPtr = 0;
        if (filterNode is not null)
        {
            filterPtr = FilterCompiler.Compile(engineHandle, kind, filterNode);
        }
        try
        {
            var code = NativeMethods.QueryCurrent(
                partitionHandle,
                kind: kind.NativeId,
                filter: filterPtr,
                out var query,
                out var error);
            NativeCall.ThrowIfError(code, in error);
            return query;
        }
        finally
        {
            if (filterPtr != 0)
            {
                NativeMethods.FilterFree(filterPtr);
            }
        }
    }

    /// <summary>Returns <c>null</c> after the last page.</summary>
    private DataPage? FetchNextPage(QueryHandle query, KindSchema kind, CancellationToken ct)
    {
        using var cancel = NativeCancelScope.Create(ct);
        var code = NativeMethods.QueryNext(
            query,
            maxRows: QueryPageSize,
            cancel.Handle,
            out var data,
            out var error);
        NativeCall.ThrowIfError(code, in error, ct);
        if (data == 0)
        {
            return null;
        }

        return new DataPage(data, kind, _engine.Calls);
    }

    /// <summary>Closes this partition and any queries opened from it. Their results stay readable.</summary>
    /// <exception cref="InvalidOperationException">
    /// A call on the partition, or on something that came from it, was not awaited. It was stopped, and the
    /// partition is closed. A save changed nothing, unless it was already committing. Its task tells which.
    /// </exception>
    public ValueTask DisposeAsync() => Calls.Close();
}
