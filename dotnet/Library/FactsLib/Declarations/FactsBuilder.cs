using FactsLib.Generated;
using FactsLib.Native;
using Microsoft.Data.Sqlite;

namespace FactsLib;

/// <summary>Declares input folders, partition key, and fact kinds before opening an engine.</summary>
public sealed class FactsBuilder
{
    private readonly SchemaModel _schema = new();
    private bool _opened;

    /// <summary>
    /// Declares a fact kind whose shape was generated via <see cref="FactKindAttribute" />, or returns it if it
    /// is declared already.
    /// </summary>
    public FactKindBuilder<TFact> Kind<TFact>() where TFact : notnull
    {
        EnsureNotOpened();
        var shape = FactShape<TFact>.Registered;
        if (shape is null)
        {
            var message = $"No generated shape is registered for '{typeof(TFact).FullName}'. Add [FactKind] or use AddKind<{typeof(TFact).Name}>(name).";
            throw new InvalidOperationException(message);
        }

        var kindName = typeof(TFact).Name;
        if (_schema.FindGeneratedKind(kindName, shape) is { } existing)
        {
            return new FactKindBuilder<TFact>(existing);
        }
        var kind = _schema.AddKind(kindName, typeof(TFact), shape);
        kind.SetReader<TFact>();
        var builder = new ShapeBuilder();
        shape.Declare(builder);
        kind.AddProperties(builder);
        return new FactKindBuilder<TFact>(kind);
    }

    /// <summary>Declares a fact kind bound to <typeparamref name="TFact" /> by hand.</summary>
    public FactKindBuilder<TFact> AddKind<TFact>(string name) where TFact : notnull
    {
        EnsureNotOpened();
        ArgumentException.ThrowIfNullOrEmpty(name);
        var kind = _schema.AddKind(name, typeof(TFact), shape: null);
        kind.SetReader<TFact>();
        return new FactKindBuilder<TFact>(kind);
    }

    /// <summary>Declares an untyped fact kind without a CLR class.</summary>
    public FactKindBuilder AddKind(string name)
    {
        EnsureNotOpened();
        ArgumentException.ThrowIfNullOrEmpty(name);
        var kind = _schema.AddKind(name, clrType: null, shape: null);
        return new FactKindBuilder(kind);
    }

    /// <summary>Starts declaring a rule whose jobs read the members of <typeparamref name="TInputs" />.</summary>
    public RuleOutputsBuilder<TInputs> Rule<TInputs>() where TInputs : notnull
    {
        EnsureNotOpened();
        return new RuleOutputsBuilder<TInputs>(_schema);
    }

    /// <summary>Starts declaring a rule without classes for its inputs and outputs.</summary>
    public RuleOutputsBuilder Rule()
    {
        EnsureNotOpened();
        return new RuleOutputsBuilder(_schema);
    }

    /// <summary>Declares the partition key type, or returns it if it is declared already.</summary>
    public PartitionKey<TKey> PartitionKey<TKey>() where TKey : notnull
    {
        EnsureNotOpened();
        if (typeof(TKey) == typeof(FactFile))
        {
            throw new ArgumentException("FactFile cannot be used as a partition key.");
        }
        if (_schema.PartitionKey is { } existing)
        {
            if (existing.ClrType == typeof(TKey))
            {
                return new PartitionKey<TKey>(existing);
            }
            throw new InvalidOperationException("Another partition key has already been declared.");
        }

        var shape = PartitionKeyShape<TKey>.Registered;
        if (shape is not null)
        {
            var pk = _schema.SetPartitionKey(typeof(TKey), shape);
            var sb = new ShapeBuilder();
            shape.Declare(sb);
            pk.AddProperties(sb);
            return new PartitionKey<TKey>(pk);
        }

        if (PropertyCodec<TKey>.Instance is not null)
        {
            var pk = _schema.SetPartitionKey(typeof(TKey), shape: null);
            pk.Declare<TKey>("Value", FactsPropertyFlags.Key);
            return new PartitionKey<TKey>(pk);
        }

        var message = $"No partition key shape is registered for '{typeof(TKey).FullName}', and it is not a supported leaf type.";
        throw new InvalidOperationException(message);
    }

    /// <summary>Declares an untyped partition key whose properties are added by hand.</summary>
    public PartitionKeyBuilder AddPartitionKey()
    {
        EnsureNotOpened();
        if (_schema.PartitionKey is not null)
        {
            throw new InvalidOperationException("A partition key has already been declared.");
        }
        var pk = _schema.SetPartitionKey(clrType: null, shape: null);
        return new PartitionKeyBuilder(pk);
    }

    /// <summary>Declares or returns an input folder by name.</summary>
    public InputFolder InputFolder(string name)
    {
        ArgumentException.ThrowIfNullOrEmpty(name);
        if (_schema.InputFolders.Find(name) is { } existing)
        {
            return existing;
        }
        EnsureNotOpened();
        return _schema.InputFolders.Add(name);
    }

    /// <summary>
    /// Declares an output folder, or finds it by its name. The result adds the files of facts to it, and converts to
    /// the <see cref="FactsLib.OutputFolder" />.
    /// </summary>
    public OutputFolderBuilder OutputFolder(string name)
    {
        ArgumentException.ThrowIfNullOrEmpty(name);
        EnsureNotOpened();
        var folder = _schema.OutputFolders.Find(name) ?? _schema.OutputFolders.Add(name);
        return new OutputFolderBuilder(_schema, folder);
    }

    /// <summary>Declares an output folder, or finds it by its name, and adds the files of facts to it.</summary>
    /// <param name="name">The name of the folder, which is not saved.</param>
    /// <param name="configure">Adds the files.</param>
    public OutputFolder OutputFolder(string name, Action<OutputFolderBuilder> configure)
    {
        ArgumentNullException.ThrowIfNull(configure);
        var folder = OutputFolder(name);
        configure(folder);
        return folder;
    }

    /// <summary>
    /// Opens or creates the database described by a connection string of <c>Microsoft.Data.Sqlite</c>. Settings
    /// that only matter to other connections are ignored.
    /// </summary>
    /// <inheritdoc cref="Open(DatabaseOptions, OpenHandlers, CancellationToken)" path="/exception" />
    public async Task<FactsEngine> Open(string connectionString, OpenHandlers handlers, CancellationToken ct)
    {
        ArgumentException.ThrowIfNullOrEmpty(connectionString);
        var options = ParseConnectionString(connectionString);
        return await Open(options, handlers, ct)
            .ConfigureAwait(false);
    }

    /// <summary>
    /// Opens or creates the database described by <paramref name="options" />. If it cannot be used as it is,
    /// <paramref name="handlers" /> decide what to do.
    /// </summary>
    /// <exception cref="InvalidOperationException">
    /// A handler returned without doing what the database needs. The exception names the handler.
    /// </exception>
    public async Task<FactsEngine> Open(DatabaseOptions options, OpenHandlers handlers, CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(handlers);
        ct.ThrowIfCancellationRequested();
        if (string.IsNullOrEmpty(options.Path))
        {
            throw new ArgumentException(message: "The path of the database is missing.", paramName: nameof(options));
        }
        var openMode = options.NativeMode;
        var busyTimeoutMs = options.BusyTimeoutMs;

        _opened = true;
        _schema.Freeze();
        _schema.FinalizeAndValidate();

        var engine = await Task.Run(
                () => OpenCore(
                    path: options.Path,
                    password: options.Password ?? string.Empty,
                    vfs: options.Vfs ?? string.Empty,
                    filesFolder: options.FilesFolder ?? string.Empty,
                    openMode: openMode,
                    busyTimeoutMs: busyTimeoutMs,
                    shuffleSeed: options.ShuffleSeed,
                    schema: _schema,
                    ct: ct),
                ct)
            .ConfigureAwait(false);
        var isReady = false;
        try
        {
            await engine.Settle(handlers, ct)
                .ConfigureAwait(false);
            isReady = true;
            return engine;
        }
        finally
        {
            if (!isReady)
            {
                await engine.DisposeAsync()
                    .ConfigureAwait(false);
            }
        }
    }

    private static DatabaseOptions ParseConnectionString(string connectionString)
    {
        var csb = new SqliteConnectionStringBuilder(connectionString);
        if (string.IsNullOrEmpty(csb.DataSource))
        {
            throw new ArgumentException(message: "Connection string must specify a Data Source.", paramName: nameof(connectionString));
        }

        var mode = csb.Mode switch
        {
            SqliteOpenMode.ReadWriteCreate => DatabaseMode.OpenOrCreate,
            SqliteOpenMode.ReadWrite => DatabaseMode.OpenExisting,
            SqliteOpenMode.ReadOnly => throw new ArgumentException(
                message: "Mode=ReadOnly is not supported by FactsEngine.",
                paramName: nameof(connectionString)),
            SqliteOpenMode.Memory => throw new ArgumentException(
                message: "Mode=Memory is not supported; use Data Source=:memory: instead.",
                paramName: nameof(connectionString)),
            _ => throw new ArgumentException(
                message: "Unsupported SQLite open mode.",
                paramName: nameof(connectionString)),
        };
        var isInMemory = csb.DataSource == ":memory:";
        if (isInMemory && csb.Cache == SqliteCacheMode.Shared)
        {
            var message = "Cache=Shared is not supported with Data Source=:memory:, "
                + "because the engine's in-memory database is its own.";
            throw new ArgumentException(message: message, paramName: nameof(connectionString));
        }
        var busyTimeout = TimeSpan.FromSeconds(csb.DefaultTimeout);
        if (busyTimeout < TimeSpan.Zero || busyTimeout > DatabaseOptions.MaxBusyTimeout)
        {
            throw new ArgumentOutOfRangeException(
                paramName: nameof(connectionString),
                message: "Default Timeout must be between 0 and 2147483 seconds.");
        }
        return new DatabaseOptions
        {
            Path = csb.DataSource,
            Mode = mode,
            BusyTimeout = busyTimeout,
            Vfs = csb.Vfs,
            Password = csb.Password,
        };
    }

    private void EnsureNotOpened()
    {
        if (_opened)
        {
            throw new InvalidOperationException("Cannot modify declarations after Open has been called.");
        }
    }

    private static unsafe FactsEngine OpenCore(
        string path,
        string password,
        string vfs,
        string filesFolder,
        FactsOpenMode openMode,
        uint busyTimeoutMs,
        ulong shuffleSeed,
        SchemaModel schema,
        CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        Engine.EnsureSqliteConnected();

        NativeCall.ThrowIfError(NativeMethods.SchemaCreate(out var nativeSchema, out var error), in error);
        try
        {
            foreach (var folder in schema.InputFolders.All)
            {
                var nameBytes = NativeCall.ToUtf8Bytes(folder.Name);
                fixed (byte* namePtr = nameBytes)
                {
                    var nameText = NativeText.FromBytes(namePtr, nameBytes.Length);
                    var folderCode = NativeMethods.SchemaAddInputFolder(nativeSchema, nameText, out error);
                    NativeCall.ThrowIfError(folderCode, in error);
                }
            }

            if (schema.PartitionKey is { } pk)
            {
                AddNativeProperties(nativeSchema, NativeMethods.PartitionKeyKind, pk);
            }

            foreach (var kind in schema.Kinds)
            {
                var kindBytes = NativeCall.ToUtf8Bytes(kind.Name);
                NativeKindId kindId;
                fixed (byte* kindPtr = kindBytes)
                {
                    var kindText = NativeText.FromBytes(kindPtr, kindBytes.Length);
                    var kindCode = NativeMethods.SchemaAddKind(nativeSchema, kindText, out kindId, out error);
                    NativeCall.ThrowIfError(kindCode, in error);
                }
                EnsureSameId(found: kindId, expected: kind.NativeId, what: "kind");
                AddNativeProperties(nativeSchema, kindId, kind);
            }

            foreach (var folder in schema.OutputFolders.All)
            {
                AddNativeOutputFolder(nativeSchema, folder);
            }

            foreach (var rule in schema.Rules)
            {
                NativeRuleWriter.Add(nativeSchema, rule);
            }

            var pathBytes = NativeCall.ToUtf8Bytes(path);
            var passwordBytes = NativeCall.ToUtf8Bytes(password);
            var vfsBytes = NativeCall.ToUtf8Bytes(vfs);
            var folderBytes = NativeCall.ToUtf8Bytes(filesFolder);
            fixed (byte* pathPtr = pathBytes, passwordPtr = passwordBytes, vfsPtr = vfsBytes, folderPtr = folderBytes)
            {
                var options = new NativeOpenOptions
                {
                    Path = NativeText.FromBytes(pathPtr, pathBytes.Length),
                    Password = NativeText.FromBytes(passwordPtr, passwordBytes.Length),
                    Vfs = NativeText.FromBytes(vfsPtr, vfsBytes.Length),
                    FilesFolder = NativeText.FromBytes(folderPtr, folderBytes.Length),
                    Mode = openMode,
                    BusyTimeoutMs = busyTimeoutMs,
                    ShuffleSeed = shuffleSeed,
                };
                var openCode = NativeMethods.Open(
                    in options,
                    schema: nativeSchema,
                    engine: out var engineHandle,
                    error: out error);
                NativeCall.ThrowIfError(openCode, in error);
                return new FactsEngine(engineHandle, schema, ReadRuleOrder(engineHandle, schema));
            }
        }
        finally
        {
            NativeMethods.SchemaFree(nativeSchema);
        }
    }

    private static unsafe void AddNativeOutputFolder(nint nativeSchema, OutputFolder folder)
    {
        var nameBytes = NativeCall.ToUtf8Bytes(folder.Name);
        NativeOutputFolderId folderId;
        NativeError error;
        fixed (byte* namePtr = nameBytes)
        {
            var name = NativeText.FromBytes(namePtr, nameBytes.Length);
            var code = NativeMethods.SchemaAddOutputFolder(nativeSchema, name, out folderId, out error);
            NativeCall.ThrowIfError(code, in error);
        }
        EnsureSameId(found: folderId, expected: folder.NativeId, what: "output folder");

        foreach (var file in folder.Files)
        {
            var code = NativeMethods.SchemaAddPublishedFile(
                nativeSchema,
                folderId,
                file.Kind.NativeId,
                file.NativeId,
                out error);
            NativeCall.ThrowIfError(code, in error);
        }
    }

    private static unsafe void AddNativeProperties(nint nativeSchema, NativeKindId kindId, KindSchema kind)
    {
        foreach (var prop in kind.Properties)
        {
            var nameBytes = NativeCall.ToUtf8Bytes(prop.Name);
            fixed (byte* namePtr = nameBytes)
            {
                var declaration = new NativePropertyDeclaration
                {
                    Name = NativeText.FromBytes(namePtr, nameBytes.Length),
                    Type = prop.Descriptor.Type,
                    Keep = prop.Descriptor.Keep,
                    Flags = prop.Flags,
                };
                var code = NativeMethods.SchemaAddProperty(
                    nativeSchema,
                    kind: kindId,
                    in declaration,
                    property: out var propId,
                    error: out var error);
                NativeCall.ThrowIfError(code, in error);
                EnsureSameId(found: propId, expected: prop.NativeId, what: "property");
            }
        }
    }

    /// <summary>Returns the rules so that each comes after those it depends on.</summary>
    private static RuleSchema[] ReadRuleOrder(EngineHandle engine, SchemaModel schema)
    {
        NativeCall.ThrowIfError(NativeMethods.RuleCount(engine, out var count, out var error), in error);
        var order = new RuleSchema[count];
        for (uint position = 0; position < count; position++)
        {
            NativeCall.ThrowIfError(NativeMethods.RuleAt(engine, position: position, rule: out var rule, out error), in error);
            order[position] = schema.GetRule(rule);
        }
        return order;
    }

    internal static void EnsureSameId<T>(T found, T expected, string what) where T : struct, IEquatable<T>
    {
        if (!found.Equals(expected))
        {
            var message = $"Native {what} id {found} does not match declared index {expected}.";
            throw new EngineBugException(message);
        }
    }
}
