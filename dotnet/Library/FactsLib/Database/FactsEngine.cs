using System.Runtime.InteropServices;
using FactsLib.Native;

namespace FactsLib;

/// <summary>An open FactsLib database engine.</summary>
public sealed class FactsEngine : IAsyncDisposable
{
    private readonly EngineHandle _handle;
    private bool _needsMigration;

    internal FactsEngine(EngineHandle handle, SchemaModel schema, bool needsMigration, RuleSchema[] ruleOrder)
    {
        _handle = handle;
        Calls = new RunningCalls(owner: "engine", handle);
        Schema = schema;
        _needsMigration = needsMigration;
        RuleOrder = ruleOrder;
    }

    internal SchemaModel Schema { get; }

    /// <summary>All declared rules, each after those it depends on.</summary>
    internal IReadOnlyList<RuleSchema> RuleOrder { get; }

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
        PartitionKeyValueBuilder key,
        PartitionOptions options,
        CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(key);
        ArgumentNullException.ThrowIfNull(options);
        ct.ThrowIfCancellationRequested();

        Calls.ThrowIfClosed();
        if (!ReferenceEquals(objA: key.Schema.OwnerSchema, objB: Schema))
        {
            throw new ArgumentException(message: "PartitionKeyValueBuilder does not belong to this engine.", paramName: nameof(key));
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
                    var folders = new NativeTexts
                    {
                        Items = ptr,
                        Count = (uint) count,
                    };
                    var code = NativeMethods.PartitionOpen(
                        _handle,
                        key: batch,
                        mode: (FactsPartitionMode) mode,
                        folders,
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
    /// Closes this engine and everything that came from it, including query results. Open runs are cancelled. Values
    /// copied with <c>GetValue()</c> keep working.
    /// </summary>
    /// <exception cref="InvalidOperationException">
    /// A call on the engine, or on something that came from it, was not awaited. It was stopped, and the engine
    /// is closed. A save changed nothing, unless it was already committing. Its task tells which.
    /// </exception>
    /// <exception cref="DatabaseException">
    /// An open run could not be cancelled. The engine is closed anyway, and the run counts as interrupted once
    /// another one starts.
    /// </exception>
    public ValueTask DisposeAsync() => Calls.Close();
}
