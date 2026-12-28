using System.Runtime.InteropServices;
using FactsLib.Native;

namespace FactsLib;

/// <summary>An open FactsLib database engine.</summary>
public sealed class FactsEngine : IAsyncDisposable
{
    private readonly EngineHandle _handle;

    internal FactsEngine(EngineHandle handle, SchemaModel schema, RuleSchema[] ruleOrder)
    {
        _handle = handle;
        Calls = new RunningCalls(owner: "engine", handle);
        Schema = schema;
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

    /// <summary>Asks the handlers for what the database needs before it can be used.</summary>
    /// <exception cref="InvalidOperationException">A handler returned, but the database still needs the same.</exception>
    internal async Task Settle(OpenHandlers handlers, CancellationToken ct)
    {
        var handled = FactsNeed.Nothing;
        while (true)
        {
            var (need, folder) = await Calls.Run("Open", GetNeed, ct)
                .ConfigureAwait(false);
            if (need == FactsNeed.Nothing)
            {
                return;
            }
            if (need == handled)
            {
                throw NotSettled(need);
            }
            await Handle(need, folder, handlers, ct)
                .ConfigureAwait(false);
            handled = need;
        }
    }

    private Task Handle(FactsNeed need, string folder, OpenHandlers handlers, CancellationToken ct)
    {
        return need switch
        {
            FactsNeed.Migration => handlers.OnMigrationNeeded(new MigrationNeed(this), ct),
            FactsNeed.FilesFolder => handlers.OnFilesFolderMissing(new FilesFolderNeed(this, folder), ct),
            _ => throw new EngineBugException("The engine named an unknown need."),
        };
    }

    private static InvalidOperationException NotSettled(FactsNeed need)
    {
        if (need == FactsNeed.Migration)
        {
            return new InvalidOperationException(
                """
                OnMigrationNeeded did not call Migrate, so the database still needs a migration.
                """);
        }
        return new InvalidOperationException(
            """
            OnFilesFolderMissing called neither UseFolder nor CreateFolder, so the files folder is still missing.
            """);
    }

    private UnsettledNeed GetNeed()
    {
        var code = NativeMethods.GetNeed(_handle, out var need, out var folder, out var error);
        NativeCall.ThrowIfError(code, in error);
        return new UnsettledNeed(need, folder.ToString());
    }

    /// <param name="Need">What the database needs before anything else can be done with it.</param>
    /// <param name="Folder">The files folder that the engine looked for.</param>
    private readonly record struct UnsettledNeed(FactsNeed Need, string Folder);

    /// <summary>Does the work of <see cref="MigrationNeed.Migrate" />.</summary>
    internal async Task Migrate(CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        await Calls.Run(
                nameof(Migrate),
                () => NativeCall.ThrowIfError(NativeMethods.Migrate(_handle, out var error), in error),
                ct)
            .ConfigureAwait(false);
    }

    /// <summary>Does the work of <see cref="FilesFolderNeed.UseFolder" />.</summary>
    internal async Task UseFilesFolder(string path, CancellationToken ct)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        ct.ThrowIfCancellationRequested();
        await Calls.Run(nameof(FilesFolderNeed.UseFolder), () => UseFilesFolderSync(path), ct)
            .ConfigureAwait(false);
    }

    private unsafe void UseFilesFolderSync(string path)
    {
        var bytes = NativeCall.ToUtf8Bytes(path);
        fixed (byte* ptr = bytes)
        {
            var text = NativeText.FromBytes(ptr, bytes.Length);
            NativeCall.ThrowIfError(NativeMethods.UseFilesFolder(_handle, text, out var error), in error);
        }
    }

    /// <summary>Does the work of <see cref="FilesFolderNeed.CreateFolder" />.</summary>
    internal async Task CreateFilesFolder(CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        await Calls.Run(
                nameof(FilesFolderNeed.CreateFolder),
                () => NativeCall.ThrowIfError(NativeMethods.CreateFilesFolder(_handle, out var error), in error),
                ct)
            .ConfigureAwait(false);
    }

    /// <summary>
    /// Deletes the files that jobs and change sets wrote and that no saved fact has. It skips the files of open change
    /// sets, and files that the system does not let it delete. Input files are never deleted.
    /// </summary>
    /// <exception cref="RunAlreadyOpenException">A partition has an open run. The exception names it.</exception>
    public async Task DeleteUnusedFiles(CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        await Calls.Run(
                nameof(DeleteUnusedFiles),
                () =>
                {
                    using var cancel = NativeCancelScope.Create(ct);
                    var code = NativeMethods.DeleteUnusedFiles(_handle, cancel.Handle, out var error);
                    NativeCall.ThrowIfError(code, in error, ct);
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
                    return new Partition(partitionHandle, this, folderPaths);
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
