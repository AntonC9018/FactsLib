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
        if (typeof(TKey) == typeof(FileContent))
        {
            throw new ArgumentException("FileContent cannot be used as a partition key.");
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
        if (_schema.TryGetInputFolder(name, out var existing))
        {
            return existing;
        }
        EnsureNotOpened();
        return _schema.AddInputFolder(name);
    }

    /// <summary>
    /// Opens or creates the database described by a connection string of <c>Microsoft.Data.Sqlite</c>. Settings
    /// that only matter to other connections are ignored.
    /// </summary>
    public async Task<FactsEngine> Open(string connectionString, CancellationToken ct)
    {
        ArgumentException.ThrowIfNullOrEmpty(connectionString);
        var options = ParseConnectionString(connectionString);
        return await Open(options, ct)
            .ConfigureAwait(false);
    }

    /// <summary>Opens or creates the database described by <paramref name="options" />.</summary>
    public async Task<FactsEngine> Open(DatabaseOptions options, CancellationToken ct)
    {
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

        return await Task.Run(
                () => OpenCore(
                    path: options.Path,
                    password: options.Password ?? string.Empty,
                    vfs: options.Vfs ?? string.Empty,
                    openMode: openMode,
                    busyTimeoutMs: busyTimeoutMs,
                    schema: _schema,
                    ct: ct),
                ct)
            .ConfigureAwait(false);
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
        FactsOpenMode openMode,
        uint busyTimeoutMs,
        SchemaModel schema,
        CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        Engine.EnsureSqliteConnected();

        NativeCall.ThrowIfError(NativeMethods.SchemaCreate(out var nativeSchema, out var error), in error);
        try
        {
            foreach (var folder in schema.InputFolders)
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

            foreach (var rule in schema.Rules)
            {
                AddNativeRule(nativeSchema, rule);
            }

            var pathBytes = NativeCall.ToUtf8Bytes(path);
            var passwordBytes = NativeCall.ToUtf8Bytes(password);
            var vfsBytes = NativeCall.ToUtf8Bytes(vfs);
            fixed (byte* pathPtr = pathBytes, passwordPtr = passwordBytes, vfsPtr = vfsBytes)
            {
                var options = new NativeOpenOptions
                {
                    Path = NativeText.FromBytes(pathPtr, pathBytes.Length),
                    Password = NativeText.FromBytes(passwordPtr, passwordBytes.Length),
                    Vfs = NativeText.FromBytes(vfsPtr, vfsBytes.Length),
                    Mode = openMode,
                    BusyTimeoutMs = busyTimeoutMs,
                };
                var openCode = NativeMethods.Open(
                    in options,
                    schema: nativeSchema,
                    engine: out var engineHandle,
                    needsMigrate: out var needsMigrate,
                    error: out error);
                NativeCall.ThrowIfError(openCode, in error);
                return new FactsEngine(engineHandle, schema, needsMigrate, ReadRuleOrder(engineHandle, schema));
            }
        }
        finally
        {
            NativeMethods.SchemaFree(nativeSchema);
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

    private static unsafe void AddNativeRule(nint nativeSchema, RuleSchema rule)
    {
        NativeRuleId ruleId;
        NativeError error;
        var nameBytes = NativeCall.ToUtf8Bytes(rule.Name);
        fixed (byte* namePtr = nameBytes)
        {
            var declaration = new NativeRuleDeclaration
            {
                Name = NativeText.FromBytes(namePtr, nameBytes.Length),
                ImplementationVersion = (uint) rule.Version,
            };
            var code = NativeMethods.SchemaAddRule(
                nativeSchema,
                in declaration,
                rule: out ruleId,
                out error);
            NativeCall.ThrowIfError(code, in error);
        }
        EnsureSameId(found: ruleId, expected: rule.NativeId, what: "rule");

        foreach (var output in rule.Outputs)
        {
            var code = NativeMethods.RuleAddOutput(
                nativeSchema,
                rule: ruleId,
                kind: output.Kind.NativeId,
                output.Cardinality,
                out error);
            NativeCall.ThrowIfError(code, in error);
        }
        foreach (var input in rule.Inputs)
        {
            var inputBytes = NativeCall.ToUtf8Bytes(input.Name);
            fixed (byte* inputPtr = inputBytes)
            {
                var declaration = new NativeInputDeclaration
                {
                    Name = NativeText.FromBytes(inputPtr, inputBytes.Length),
                    Kind = input.Kind.NativeId,
                    Role = FactsInputRole.Anchor,
                };
                var code = NativeMethods.RuleAddInput(
                    nativeSchema,
                    rule: ruleId,
                    in declaration,
                    input: out var inputId,
                    out error);
                NativeCall.ThrowIfError(code, in error);
                EnsureSameId(found: inputId, expected: input.NativeId, what: "input");
            }
            if (input.InvalidatingProperties is { } properties)
            {
                DeclareInvalidation(nativeSchema, input.NativeId, properties);
            }
        }
    }

    private static unsafe void DeclareInvalidation(
        nint nativeSchema,
        NativeInputId input,
        IReadOnlyList<PropertySchema> properties)
    {
        FactsErrorCode code;
        NativeError error;
        if (properties.Count == 0)
        {
            code = NativeMethods.InputInvalidatedOnlyByExistence(nativeSchema, input, out error);
            NativeCall.ThrowIfError(code, in error);
            return;
        }
        NativePropertyId[] ids = [.. properties.Select(static property => property.NativeId)];
        fixed (NativePropertyId* items = ids)
        {
            var list = new NativePropertyIds
            {
                Items = items,
                Count = (uint) ids.Length,
            };
            code = NativeMethods.InputInvalidatedWhenAnyOfTheseChange(nativeSchema, input, list, out error);
            NativeCall.ThrowIfError(code, in error);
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
            order[position] = schema.Rules[checked((int) rule.Number)];
        }
        return order;
    }

    private static void EnsureSameId<T>(T found, T expected, string what) where T : struct, IEquatable<T>
    {
        if (!found.Equals(expected))
        {
            var message = $"Native {what} id {found} does not match declared index {expected}.";
            throw new EngineBugException(message);
        }
    }
}
