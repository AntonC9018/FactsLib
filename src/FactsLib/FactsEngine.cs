using System.Linq.Expressions;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using FactsLib.Native;

namespace FactsLib;

/// <summary>An open FactsLib database engine.</summary>
public sealed class FactsEngine : IAsyncDisposable
{
    private readonly NativeEngine _handle;
    private readonly Lock _gate = new();
    private readonly ConditionalWeakTable<DataPage, object?> _livePages = new();
    private volatile bool _disposed;
    private bool _needsMigration;

    internal FactsEngine(NativeEngine handle, SchemaModel schema, bool needsMigration)
    {
        _handle = handle;
        Schema = schema;
        _needsMigration = needsMigration;
    }

    internal SchemaModel Schema { get; }

    internal bool IsDisposed => _disposed;

    internal void ThrowIfDisposed() => ObjectDisposedException.ThrowIf(_disposed, this);

    internal NativeEngine RequireHandle()
    {
        ThrowIfDisposed();
        return _handle;
    }

    /// <summary>
    /// Makes disposing the engine free <paramref name="page" />, without keeping the page alive until then.
    /// </summary>
    internal void AddPage(DataPage page)
    {
        lock (_gate)
        {
            ThrowIfDisposed();
            _livePages.Add(page, value: null);
        }
    }

    /// <summary>Whether the database schema must be migrated before use.</summary>
    public bool NeedsMigration
    {
        get
        {
            ThrowIfDisposed();
            return Volatile.Read(ref _needsMigration);
        }
    }

    /// <summary>Migrates the database to match the schema this engine was opened with.</summary>
    public async Task Migrate(CancellationToken ct)
    {
        var handle = RequireHandle();
        ct.ThrowIfCancellationRequested();

        await Task.Run(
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

        var engineHandle = RequireHandle();
        var pkSchema = declared.Schema;
        if (pkSchema is null)
        {
            throw new ArgumentException(message: "PartitionKey is not initialized.", paramName: nameof(declared));
        }
        if (!ReferenceEquals(objA: pkSchema.OwnerSchema, objB: Schema))
        {
            throw new ArgumentException(message: "PartitionKey does not belong to this engine.", paramName: nameof(declared));
        }

        var buffer = new FactRowBuffer(pkSchema);
        pkSchema.WritePartitionKey(key, buffer);
        return await OpenPartitionCore(engineHandle, buffer, options, ct)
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

        var engineHandle = RequireHandle();
        if (!ReferenceEquals(objA: key.Schema.OwnerSchema, objB: Schema))
        {
            throw new ArgumentException(message: "PartitionKeyBuilder does not belong to this engine.", paramName: nameof(key));
        }

        return await OpenPartitionCore(engineHandle, key.Buffer.Clone(), options, ct)
            .ConfigureAwait(false);
    }

    private async Task<Partition> OpenPartitionCore(
        NativeEngine engineHandle,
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

        return await Task.Run(
                () => OpenPartitionSync(engineHandle, keyBuffer, options.Mode, folderPaths, ct),
                ct)
            .ConfigureAwait(false);
    }

    private unsafe Partition OpenPartitionSync(
        NativeEngine engineHandle,
        FactRowBuffer keyBuffer,
        PartitionMode mode,
        string?[] folderPaths,
        CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        NativeCall.ThrowIfError(NativeMethods.BatchCreate(engineHandle, out var batch, out var error), in error);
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
                        engineHandle,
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
    public ValueTask DisposeAsync()
    {
        lock (_gate)
        {
            if (_disposed)
            {
                return ValueTask.CompletedTask;
            }
            _disposed = true;
        }
        _ = NativeMethods.Close(_handle, out _);
        // No page is added once the engine is disposed.
        foreach (var (page, _) in _livePages)
        {
            page.Dispose();
        }
        return ValueTask.CompletedTask;
    }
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

    private NativePartition _handle;
    private readonly FactsEngine _engine;
    private bool _disposed;

    internal Partition(NativePartition handle, FactsEngine engine)
    {
        _handle = handle;
        _engine = engine;
    }

    internal FactsEngine Engine => _engine;

    internal NativePartition RequireHandle()
    {
        ObjectDisposedException.ThrowIf(_disposed, this);
        _engine.ThrowIfDisposed();
        return _handle;
    }

    /// <summary>Creates a new in-memory change set for this partition.</summary>
    public ChangeSet NewChangeSet()
    {
        var handle = RequireHandle();
        NativeCall.ThrowIfError(
            NativeMethods.ChangeSetCreate(handle, out var changes, out var error),
            in error);
        try
        {
            var engineHandle = _engine.RequireHandle();
            NativeCall.ThrowIfError(
                NativeMethods.BatchCreate(engineHandle, out var batch, out error),
                in error);
            return new ChangeSet(handle: changes, batch: batch, _engine);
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

        return await Task.Run(() => InputFileSync(handle, folder, path, ct), ct)
            .ConfigureAwait(false);
    }

    private static unsafe FileContent InputFileSync(
        NativePartition handle,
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
        return StreamTyped<TFact>(kind, filterNode: null, residual: null, ct);
    }

    // A filter is either a lambda or built from property ids; both are wanted.
#pragma warning disable CR1001
    /// <summary>Streams current facts of kind <typeparamref name="TFact" /> matching <paramref name="filter" />.</summary>
    public IAsyncEnumerable<Accessor<TFact>> QueryCurrent<TFact>(Filter<TFact> filter, CancellationToken ct)
        where TFact : notnull
    {
        var kind = _engine.Schema.RequireKindByType(typeof(TFact));
        var node = filter.RequireFor(kind);
        return StreamTyped<TFact>(kind, node, residual: null, ct);
    }

    /// <summary>Streams current facts of kind <typeparamref name="TFact" /> matching the predicate.</summary>
    public IAsyncEnumerable<Accessor<TFact>> QueryCurrent<TFact>(
        Expression<Func<TFact, bool>> filter,
        CancellationToken ct) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(filter);
        var kind = _engine.Schema.RequireKindByType(typeof(TFact));
        var compiled = LambdaFilterCompiler.Compile(kind, filter);
        return StreamTyped(kind, compiled.Pushable, compiled.Residual, ct);
    }
#pragma warning restore CR1001

    /// <summary>Streams all current facts of an untyped <paramref name="kind" />.</summary>
    public IAsyncEnumerable<Accessor> QueryAllCurrent(FactKind kind, CancellationToken ct)
    {
        var schema = _engine.Schema.RequireOwned(kind, nameof(kind));
        return StreamUntyped(schema, filterNode: null, ct);
    }

    /// <summary>Streams current facts of an untyped <paramref name="kind" /> matching <paramref name="filter" />.</summary>
    public IAsyncEnumerable<Accessor> QueryCurrent(FactKind kind, Filter filter, CancellationToken ct)
    {
        var schema = _engine.Schema.RequireOwned(kind, nameof(kind));
        var node = filter.RequireFor(schema);
        return StreamUntyped(schema, node, ct);
    }

    private async IAsyncEnumerable<Accessor<TFact>> StreamTyped<TFact>(
        KindSchema kind,
        FilterNode? filterNode,
        Func<Accessor<TFact>, bool>? residual,
        [EnumeratorCancellation] CancellationToken ct) where TFact : notnull
    {
        var pages = StreamPages(kind, filterNode, ct);
        await foreach (var page in pages.ConfigureAwait(false))
        {
            var rowCount = page.GetRowCount();
            for (uint row = 0; row < rowCount; row++)
            {
                ct.ThrowIfCancellationRequested();
                page.CheckAlive();
                var accessor = new Accessor<TFact>(page, row: row, property: 0, AccessorKind.Fact);
                if (residual is null || residual(accessor))
                {
                    yield return accessor;
                }
            }
        }
    }

    private async IAsyncEnumerable<Accessor> StreamUntyped(
        KindSchema kind,
        FilterNode? filterNode,
        [EnumeratorCancellation] CancellationToken ct)
    {
        var pages = StreamPages(kind, filterNode, ct);
        await foreach (var page in pages.ConfigureAwait(false))
        {
            var rowCount = page.GetRowCount();
            for (uint row = 0; row < rowCount; row++)
            {
                ct.ThrowIfCancellationRequested();
                page.CheckAlive();
                yield return new Accessor(page, row);
            }
        }
    }

    private async IAsyncEnumerable<DataPage> StreamPages(
        KindSchema kind,
        FilterNode? filterNode,
        [EnumeratorCancellation] CancellationToken ct)
    {
        var partitionHandle = RequireHandle();
        var engineHandle = _engine.RequireHandle();
        ct.ThrowIfCancellationRequested();

        var nativeQuery = await Task.Run(
                () => OpenQuery(engineHandle, partitionHandle, kind, filterNode),
                ct)
            .ConfigureAwait(false);
        try
        {
            while (true)
            {
                ct.ThrowIfCancellationRequested();

                var page = await Task.Run(() => FetchNextPage(nativeQuery, kind, ct), ct)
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
            await Task.Run(() => _ = NativeMethods.QueryClose(nativeQuery, out _))
                .ConfigureAwait(false);
        }
    }

    private static NativeQuery OpenQuery(
        NativeEngine engineHandle,
        NativePartition partitionHandle,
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
    private DataPage? FetchNextPage(NativeQuery query, KindSchema kind, CancellationToken ct)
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

        var page = new DataPage(data, kind, _engine);
        try
        {
            _engine.AddPage(page);
            return page;
        }
        catch
        {
            page.Dispose();
            throw;
        }
    }

    /// <summary>Closes this partition and any queries opened from it.</summary>
    public ValueTask DisposeAsync()
    {
        if (!_disposed)
        {
            _disposed = true;
            var handle = _handle;
            _handle = default;
            _ = NativeMethods.PartitionClose(handle, out _);
        }
        return ValueTask.CompletedTask;
    }
}
