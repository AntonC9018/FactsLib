using System.Runtime.InteropServices;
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
    public FactKind<TFact> Kind<TFact>() where TFact : notnull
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
            return new FactKind<TFact>(existing);
        }
        var kind = _schema.AddKind(kindName, typeof(TFact), shape);
        var builder = new ShapeBuilder();
        shape.Declare(builder);
        kind.AddProperties(builder);
        return new FactKind<TFact>(kind);
    }

    /// <summary>Declares a fact kind bound to <typeparamref name="TFact" /> by hand.</summary>
    public FactKind<TFact> AddKind<TFact>(string name) where TFact : notnull
    {
        EnsureNotOpened();
        ArgumentException.ThrowIfNullOrEmpty(name);
        var kind = _schema.AddKind(name, typeof(TFact), shape: null);
        return new FactKind<TFact>(kind);
    }

    /// <summary>Declares an untyped fact kind without a CLR class.</summary>
    public FactKind AddKind(string name)
    {
        EnsureNotOpened();
        ArgumentException.ThrowIfNullOrEmpty(name);
        var kind = _schema.AddKind(name, clrType: null, shape: null);
        return new FactKind(kind);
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
    public PartitionKey AddPartitionKey()
    {
        EnsureNotOpened();
        if (_schema.PartitionKey is not null)
        {
            throw new InvalidOperationException("A partition key has already been declared.");
        }
        var pk = _schema.SetPartitionKey(clrType: null, shape: null);
        return new PartitionKey(pk);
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
                uint kindId;
                fixed (byte* kindPtr = kindBytes)
                {
                    var kindText = NativeText.FromBytes(kindPtr, kindBytes.Length);
                    var kindCode = NativeMethods.SchemaAddKind(nativeSchema, kindText, out kindId, out error);
                    NativeCall.ThrowIfError(kindCode, in error);
                }
                if (kindId != kind.NativeId)
                {
                    var message = $"Native kind id {kindId} does not match declared index {kind.NativeId}.";
                    throw new EngineBugException(message);
                }

                AddNativeProperties(nativeSchema, kindId, kind);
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
                return new FactsEngine(engineHandle, schema, needsMigrate != 0);
            }
        }
        finally
        {
            NativeMethods.SchemaFree(nativeSchema);
        }
    }

    private static unsafe void AddNativeProperties(nint nativeSchema, uint kindId, KindSchema kind)
    {
        foreach (var prop in kind.Properties)
        {
            var nameBytes = NativeCall.ToUtf8Bytes(prop.Name);
            fixed (byte* namePtr = nameBytes)
            {
                var nameText = NativeText.FromBytes(namePtr, nameBytes.Length);
                var code = NativeMethods.SchemaAddProperty(
                    nativeSchema,
                    kind: kindId,
                    name: nameText,
                    type: prop.Descriptor.Type,
                    keep: prop.Descriptor.Keep,
                    flags: (uint) prop.Flags,
                    property: out var propId,
                    error: out var error);
                NativeCall.ThrowIfError(code, in error);
                if (propId != prop.NativeId)
                {
                    var message = $"Native property id {propId} does not match declared index {prop.NativeId}.";
                    throw new EngineBugException(message);
                }
            }
        }
    }
}

/// <summary>A declared root folder for input files.</summary>
public sealed class InputFolder
{
    internal InputFolder(string name, int index)
    {
        Name = name;
        Index = index;
    }

    /// <summary>The declared name of this input folder.</summary>
    public string Name { get; }

    internal int Index { get; }
}

/// <summary>An untyped fact kind declaration.</summary>
public readonly record struct FactKind
{
    internal readonly KindSchema? Schema;

    internal FactKind(KindSchema schema)
    {
        Schema = schema;
    }

    /// <summary>The name of the fact kind.</summary>
    public string Name => Schema?.Name ?? string.Empty;

    /// <summary>Adds a required or key property to this kind.</summary>
    public PropertyId<T> AddProperty<T>(string name, PropertyFlags flags = PropertyFlags.None) where T : notnull
    {
        var property = RequireSchema()
            .Declare<T>(name, flags.ToNative());
        return new PropertyId<T>(property);
    }

    /// <summary>Adds an optional property to this kind.</summary>
    public OptionalPropertyId<T> AddOptionalProperty<T>(string name) where T : notnull
    {
        var property = RequireSchema()
            .Declare<T>(name, FactsPropertyFlags.Optional);
        return new OptionalPropertyId<T>(property);
    }

    /// <summary>Starts building a new untyped fact of this kind.</summary>
    public Fact NewFact() => new(RequireSchema());

    /// <summary>Starts building a key for this kind.</summary>
    public FactKeyBuilder NewKey() => new(RequireSchema());

    internal KindSchema RequireSchema()
    {
        if (Schema is null)
        {
            throw new InvalidOperationException("FactKind is not initialized.");
        }
        return Schema;
    }
}

/// <summary>A fact kind declaration associated with <typeparamref name="TFact" />.</summary>
public readonly record struct FactKind<TFact> where TFact : notnull
{
    internal readonly KindSchema? Schema;

    internal FactKind(KindSchema schema)
    {
        Schema = schema;
    }

    /// <summary>The name of the fact kind.</summary>
    public string Name => Schema?.Name ?? string.Empty;

    /// <summary>Adds a required or key property to this kind.</summary>
    public PropertyId<TFact, T> AddProperty<T>(string name, PropertyFlags flags = PropertyFlags.None)
        where T : notnull
    {
        var property = RequireSchema()
            .Declare<T>(name, flags.ToNative());
        return new PropertyId<TFact, T>(property);
    }

    /// <summary>Adds an optional property to this kind.</summary>
    public OptionalPropertyId<TFact, T> AddOptionalProperty<T>(string name) where T : notnull
    {
        var property = RequireSchema()
            .Declare<T>(name, FactsPropertyFlags.Optional);
        return new OptionalPropertyId<TFact, T>(property);
    }

    /// <summary>Starts building a fact initialized from <paramref name="value" />.</summary>
    public Fact<TFact> NewFact(TFact value)
    {
        ArgumentNullException.ThrowIfNull(value);
        var schema = RequireSchema();
        var buffer = new FactRowBuffer(schema);
        schema.WriteObject(value, buffer);
        return new Fact<TFact>(buffer);
    }

    /// <summary>Starts building a key for this kind.</summary>
    public FactKeyBuilder<TFact> NewKey() => new(RequireSchema());

    /// <summary>Converts to an untyped <see cref="FactKind" />.</summary>
    public static implicit operator FactKind(FactKind<TFact> kind)
    {
        if (kind.Schema is null)
        {
            return default;
        }
        return new FactKind(kind.Schema);
    }

    internal KindSchema RequireSchema()
    {
        if (Schema is null)
        {
            throw new InvalidOperationException("FactKind is not initialized.");
        }
        return Schema;
    }
}

/// <summary>A property id of a fact kind bound to a CLR type, for code that does not know the types.</summary>
internal interface IFactPropertyId
{
    PropertySchema? Property { get; }
}

/// <summary>An untyped property identifier.</summary>
public readonly record struct PropertyId
{
    internal readonly PropertySchema? Property;

    internal PropertyId(PropertySchema? property)
    {
        Property = property;
    }

    /// <summary>The declared name of the property.</summary>
    public string Name => Property?.Name ?? string.Empty;
}

/// <summary>A required property identifier with value type <typeparamref name="T" />.</summary>
public readonly record struct PropertyId<T> where T : notnull
{
    internal readonly PropertySchema? Property;

    internal PropertyId(PropertySchema? property)
    {
        Property = property;
    }

    /// <summary>The declared name of the property.</summary>
    public string Name => Property?.Name ?? string.Empty;

    /// <summary>Converts to an untyped <see cref="PropertyId" />.</summary>
    public static implicit operator PropertyId(PropertyId<T> property) =>
        new(property.Property);

    internal PropertySchema RequireFor(KindSchema kind) => PropertySchema.Require(Property, kind);
}

/// <summary>An optional property identifier with value type <typeparamref name="T" />.</summary>
public readonly record struct OptionalPropertyId<T> where T : notnull
{
    internal readonly PropertySchema? Property;

    internal OptionalPropertyId(PropertySchema? property)
    {
        Property = property;
    }

    /// <summary>The declared name of the property.</summary>
    public string Name => Property?.Name ?? string.Empty;

    /// <summary>Builds a filter matching facts where this property is missing.</summary>
    public Filter IsMissing() => Filter.Missing(Property);

    /// <summary>Converts to an untyped <see cref="PropertyId" />.</summary>
    public static implicit operator PropertyId(OptionalPropertyId<T> property) =>
        new(property.Property);

    internal PropertySchema RequireFor(KindSchema kind) => PropertySchema.Require(Property, kind);
}

/// <summary>A required property identifier on <typeparamref name="TFact" /> with value type <typeparamref name="T" />.</summary>
public readonly record struct PropertyId<TFact, T> : IFactPropertyId where TFact : notnull where T : notnull
{
    internal readonly PropertySchema? Property;

    internal PropertyId(PropertySchema? property)
    {
        Property = property;
    }

    PropertySchema? IFactPropertyId.Property => Property;

    /// <summary>The declared name of the property.</summary>
    public string Name => Property?.Name ?? string.Empty;

    /// <summary>Converts to <see cref="PropertyId{T}" />.</summary>
    public static implicit operator PropertyId<T>(PropertyId<TFact, T> property) =>
        new(property.Property);

    /// <summary>Converts to an untyped <see cref="PropertyId" />.</summary>
    public static implicit operator PropertyId(PropertyId<TFact, T> property) =>
        new(property.Property);

    internal PropertySchema RequireFor(KindSchema kind) => PropertySchema.Require(Property, kind);
}

/// <summary>An optional property identifier on <typeparamref name="TFact" /> with value type <typeparamref name="T" />.</summary>
public readonly record struct OptionalPropertyId<TFact, T> : IFactPropertyId where TFact : notnull where T : notnull
{
    internal readonly PropertySchema? Property;

    internal OptionalPropertyId(PropertySchema? property)
    {
        Property = property;
    }

    PropertySchema? IFactPropertyId.Property => Property;

    /// <summary>The declared name of the property.</summary>
    public string Name => Property?.Name ?? string.Empty;

    /// <summary>Builds a filter matching facts where this property is missing.</summary>
    public Filter<TFact> IsMissing() => new(Filter.Missing(Property));

    /// <summary>Converts to <see cref="OptionalPropertyId{T}" />.</summary>
    public static implicit operator OptionalPropertyId<T>(OptionalPropertyId<TFact, T> property) =>
        new(property.Property);

    /// <summary>Converts to an untyped <see cref="PropertyId" />.</summary>
    public static implicit operator PropertyId(OptionalPropertyId<TFact, T> property) =>
        new(property.Property);

    internal PropertySchema RequireFor(KindSchema kind) => PropertySchema.Require(Property, kind);
}

/// <summary>A typed partition key declaration.</summary>
public readonly struct PartitionKey<TKey> where TKey : notnull
{
    internal readonly KindSchema? Schema;

    internal PartitionKey(KindSchema schema)
    {
        Schema = schema;
    }
}

/// <summary>An untyped partition key declaration.</summary>
public readonly struct PartitionKey
{
    internal readonly KindSchema? Schema;

    internal PartitionKey(KindSchema schema)
    {
        Schema = schema;
    }

    /// <summary>Adds a property to the partition key.</summary>
    public PropertyId<T> AddProperty<T>(string name) where T : notnull
    {
        var property = RequireSchema()
            .Declare<T>(name, FactsPropertyFlags.Key);
        return new PropertyId<T>(property);
    }

    /// <summary>Starts building a partition key value.</summary>
    public PartitionKeyBuilder NewKey() => new(RequireSchema());

    private KindSchema RequireSchema()
    {
        if (Schema is null)
        {
            throw new InvalidOperationException("PartitionKey is not initialized.");
        }
        return Schema;
    }
}

/// <summary>Builds an untyped partition key value.</summary>
public sealed class PartitionKeyBuilder
{
    internal readonly KindSchema Schema;
    internal readonly FactRowBuffer Buffer;

    internal PartitionKeyBuilder(KindSchema schema)
    {
        Schema = schema;
        Buffer = new FactRowBuffer(schema);
    }

    /// <summary>Sets a partition key property.</summary>
    public PartitionKeyBuilder Set<T>(PropertyId<T> property, T value) where T : notnull
    {
        Buffer.Set(property.Property, value);
        return this;
    }

    /// <summary>Copies a partition key property from an accessor.</summary>
    public PartitionKeyBuilder Set<T>(PropertyId<T> property, Accessor<T> value) where T : notnull
    {
        Buffer.SetFrom(property.Property, value);
        return this;
    }

    /// <summary>Sets a text partition key property.</summary>
    public PartitionKeyBuilder Set(PropertyId<string> property, ReadOnlySpan<char> value)
    {
        Buffer.SetText(property.Property, value);
        return this;
    }

    /// <summary>Sets a text partition key property from UTF-8 bytes.</summary>
    public PartitionKeyBuilder Set(PropertyId<string> property, ReadOnlySpan<byte> utf8)
    {
        Buffer.SetBytes(property.Property, utf8);
        return this;
    }

    /// <summary>Sets a bytes partition key property.</summary>
    public PartitionKeyBuilder Set(PropertyId<byte[]> property, ReadOnlySpan<byte> value)
    {
        Buffer.SetBytes(property.Property, value);
        return this;
    }
}

internal sealed class SchemaModel
{
    private readonly List<InputFolder> _inputFolders = [];
    private readonly Dictionary<string, InputFolder> _inputFoldersByName = new(StringComparer.Ordinal);
    private readonly List<KindSchema> _kinds = [];
    private readonly Dictionary<string, KindSchema> _kindsByName = new(StringComparer.Ordinal);
    private readonly Dictionary<Type, KindSchema> _kindsByType = [];
    private readonly Lock _finalizeGate = new();
    private volatile bool _frozen;
    private bool _finalized;

    internal IReadOnlyList<InputFolder> InputFolders => _inputFolders;
    internal IReadOnlyList<KindSchema> Kinds => _kinds;
    internal KindSchema? PartitionKey { get; private set; }

    internal void Freeze() => _frozen = true;

    internal void ThrowIfFrozen()
    {
        if (_frozen)
        {
            throw new InvalidOperationException("Cannot modify declarations after Open has been called.");
        }
    }

    internal InputFolder AddInputFolder(string name)
    {
        ThrowIfFrozen();
        var folder = new InputFolder(name, _inputFolders.Count);
        _inputFolders.Add(folder);
        _inputFoldersByName.Add(name, folder);
        return folder;
    }

    internal bool TryGetInputFolder(string name, out InputFolder folder) =>
        _inputFoldersByName.TryGetValue(name, out folder!);

    internal InputFolder GetInputFolder(string name)
    {
        if (_inputFoldersByName.TryGetValue(name, out var folder))
        {
            return folder;
        }
        var message = $"Unknown input folder '{name}'.";
        throw new EngineBugException(message);
    }

    internal void EnsureInputFolderOwned(InputFolder folder, string paramName)
    {
        var isOwned = folder.Index < _inputFolders.Count
            && ReferenceEquals(objA: _inputFolders[folder.Index], objB: folder);
        if (!isOwned)
        {
            var message = $"Input folder '{folder.Name}' does not belong to this engine.";
            throw new ArgumentException(message: message, paramName: paramName);
        }
    }

    internal KindSchema SetPartitionKey(Type? clrType, object? shape)
    {
        ThrowIfFrozen();
        var pk = new KindSchema(
            ownerSchema: this,
            nativeId: NativeMethods.PartitionKeyKind,
            name: "<partition_key>",
            clrType: clrType,
            shape: shape,
            isPartitionKey: true);
        PartitionKey = pk;
        return pk;
    }

    /// <summary>Finds a kind declared from generated code. A kind declared by hand with this name is an error.</summary>
    internal KindSchema? FindGeneratedKind(string name, object shape)
    {
        if (!_kindsByName.TryGetValue(name, out var existing))
        {
            return null;
        }
        if (existing.Shape != shape)
        {
            var message = $"Fact kind '{name}' is already declared by hand or for another type.";
            throw new InvalidOperationException(message);
        }
        return existing;
    }

    internal KindSchema AddKind(string name, Type? clrType, object? shape)
    {
        ThrowIfFrozen();
        if (_kindsByName.ContainsKey(name))
        {
            var message = $"Fact kind '{name}' is already declared.";
            throw new InvalidOperationException(message);
        }
        if (clrType is not null && _kindsByType.ContainsKey(clrType))
        {
            var message = $"Type '{clrType.FullName}' is already declared as a fact kind.";
            throw new InvalidOperationException(message);
        }
        var kind = new KindSchema(
            ownerSchema: this,
            nativeId: (uint) _kinds.Count,
            name: name,
            clrType: clrType,
            shape: shape,
            isPartitionKey: false);
        _kinds.Add(kind);
        _kindsByName.Add(name, kind);
        if (clrType is not null)
        {
            _kindsByType.Add(clrType, kind);
        }
        return kind;
    }

    internal bool TryGetKindByType(Type type, out KindSchema kind) =>
        _kindsByType.TryGetValue(type, out kind!);

    internal KindSchema RequireKindByType(Type? type)
    {
        if (type is null || !TryGetKindByType(type, out var kind))
        {
            var message = $"Type '{type?.FullName}' is not a declared fact kind on this engine.";
            throw new ArgumentException(message);
        }
        return kind;
    }

    internal KindSchema RequireOwned(FactKind kind, string? paramName = null)
    {
        var schema = kind.RequireSchema();
        EnsureKindOwned(schema, paramName);
        return schema;
    }

    internal void EnsureKindOwned(KindSchema kind, string? paramName = null)
    {
        if (!ReferenceEquals(objA: kind.OwnerSchema, objB: this))
        {
            var message = $"Fact kind '{kind.Name}' does not belong to this engine.";
            throw new ArgumentException(message: message, paramName: paramName);
        }
    }

    internal void FinalizeAndValidate()
    {
        lock (_finalizeGate)
        {
            if (_finalized)
            {
                return;
            }
            foreach (var kind in _kinds)
            {
                kind.FinalizeAndValidate();
            }
            _finalized = true;
        }
    }
}

internal sealed class KindSchema
{
    private readonly List<PropertySchema> _properties = [];
    private readonly Dictionary<string, PropertySchema> _propertiesByName = new(StringComparer.Ordinal);
    private int[] _keyPropertyIndices = [];
    private ByHandFactCodec? _byHandCodec;

    internal KindSchema(
        SchemaModel ownerSchema,
        uint nativeId,
        string name,
        Type? clrType,
        object? shape,
        bool isPartitionKey)
    {
        OwnerSchema = ownerSchema;
        NativeId = nativeId;
        Name = name;
        ClrType = clrType;
        Shape = shape;
        IsPartitionKey = isPartitionKey;
    }

    internal SchemaModel OwnerSchema { get; }
    internal string Name { get; }
    internal Type? ClrType { get; }
    internal object? Shape { get; }
    internal bool IsPartitionKey { get; }
    internal uint NativeId { get; }
    internal IReadOnlyList<PropertySchema> Properties => _properties;
    internal int[] KeyPropertyIndices => _keyPropertyIndices;

    internal PropertySchema AddProperty(
        string name,
        Type clrType,
        PropertyCodec codec,
        FactsPropertyFlags flags)
    {
        OwnerSchema.ThrowIfFrozen();
        if (_propertiesByName.ContainsKey(name))
        {
            var message = $"Property '{name}' is already declared on '{Name}'.";
            throw new InvalidOperationException(message);
        }
        var prop = new PropertySchema(this, _properties.Count, name, clrType, codec, flags);
        _properties.Add(prop);
        _propertiesByName.Add(name, prop);
        if ((flags & FactsPropertyFlags.Key) != 0)
        {
            Array.Resize(ref _keyPropertyIndices, _keyPropertyIndices.Length + 1);
            _keyPropertyIndices[^1] = prop.Index;
        }
        return prop;
    }

    internal ReadOnlySpan<PropertySchema> AllProperties => CollectionsMarshal.AsSpan(_properties);

    internal ReadOnlySpan<PropertySchema> GetPropertyRange(uint start, int count)
    {
        var end = (long) start + count;
        if (end > _properties.Count)
        {
            var message = $"Property range [{start}..{end}) is out of range for kind '{Name}'.";
            throw new EngineBugException(message);
        }
        return AllProperties.Slice(start: (int) start, length: count);
    }

    /// <summary>Adds a property declared by the host.</summary>
    internal PropertySchema Declare<T>(string name, FactsPropertyFlags flags)
    {
        ArgumentException.ThrowIfNullOrEmpty(name);
        ThrowIfNullable<T>(flags);
        return AddProperty(name, typeof(T), PropertyCodec<T>.Required, flags);
    }

    private static void ThrowIfNullable<T>(FactsPropertyFlags flags)
    {
        if (Nullable.GetUnderlyingType(typeof(T)) is not { } type)
        {
            return;
        }
        var isKey = (flags & FactsPropertyFlags.Key) != 0;
        var advice = isKey
            ? $"A key property always has a value, so use '{type.Name}'."
            : $"Use AddOptionalProperty<{type.Name}> for a property that may be missing.";
        var message = $"A property cannot have the nullable type '{type.Name}?'. {advice}";
        throw new ArgumentException(message);
    }

    /// <summary>Adds the properties declared by generated code.</summary>
    internal void AddProperties(ShapeBuilder declared)
    {
        foreach (var property in declared.Properties)
        {
            var added = AddProperty(property.Name, property.ClrType, property.Codec, property.Flags);
            added.IsClrMapped = true;
        }
    }

    internal bool TryGetProperty(string name, out PropertySchema property) =>
        _propertiesByName.TryGetValue(name, out property!);

    internal void FinalizeAndValidate()
    {
        if (ClrType is not null && Shape is null && !IsPartitionKey)
        {
            _byHandCodec = ByHandFactCodec.Build(ClrType, this);
        }
    }

    internal void WriteObject<TFact>(TFact value, IShapeTarget target) where TFact : notnull
    {
        if (Shape is FactShape<TFact> factShape)
        {
            factShape.Write(value, new ShapeWriter(target));
            return;
        }
        if (_byHandCodec is not null)
        {
            _byHandCodec.Write(value, target);
            return;
        }
        var message = $"Kind '{Name}' has no writer for '{typeof(TFact).FullName}'.";
        throw new InvalidOperationException(message);
    }

    internal void WritePartitionKey<TKey>(TKey key, IShapeTarget target) where TKey : notnull
    {
        if (Shape is PartitionKeyShape<TKey> pkShape)
        {
            pkShape.Write(key, new ShapeWriter(target));
            return;
        }
        if (PropertyCodec<TKey>.Instance is not null)
        {
            target.SetValue(0, key);
            return;
        }
        var message = $"Partition key has no writer for '{typeof(TKey).FullName}'.";
        throw new InvalidOperationException(message);
    }

    internal object ReadByHand(RowLocation row)
    {
        if (_byHandCodec is null)
        {
            var message = $"Kind '{Name}' has no by-hand reader.";
            throw new InvalidOperationException(message);
        }
        return _byHandCodec.Read(row);
    }

    internal bool HasByHandReader => _byHandCodec is not null;
}

internal static class PropertyFlagsConversion
{
    internal static FactsPropertyFlags ToNative(this PropertyFlags flags)
    {
        return flags switch
        {
            PropertyFlags.None => FactsPropertyFlags.None,
            PropertyFlags.Key => FactsPropertyFlags.Key,
            _ => throw new ArgumentOutOfRangeException(nameof(flags), flags, "Unknown property flags."),
        };
    }
}

internal sealed class PropertySchema
{
    internal PropertySchema(
        KindSchema kind,
        int index,
        string name,
        Type clrType,
        PropertyCodec codec,
        FactsPropertyFlags flags)
    {
        Kind = kind;
        Index = index;
        Name = name;
        ClrType = clrType;
        Codec = codec;
        Flags = flags;
        NativeId = (uint) index;
    }

    internal KindSchema Kind { get; }
    internal int Index { get; }
    internal uint NativeId { get; }
    internal string Name { get; }
    internal Type ClrType { get; }
    internal PropertyCodec Codec { get; }
    internal PropertyDescriptor Descriptor => Codec.Descriptor;
    internal FactsPropertyFlags Flags { get; }
    internal bool IsClrMapped { get; set; }
    /// <summary>Checks the property of a property id, which is <c>null</c> if the id is not initialized.</summary>
    internal static PropertySchema Require(PropertySchema? property)
    {
        if (property is null)
        {
            throw new ArgumentException("PropertyId is not initialized.");
        }
        return property;
    }

    internal static PropertySchema Require(PropertySchema? property, KindSchema expected)
    {
        var required = Require(property);
        if (!ReferenceEquals(objA: required.Kind, objB: expected))
        {
            var message = $"Property '{required.Name}' belongs to kind '{required.Kind.Name}', not '{expected.Name}'.";
            throw new ArgumentException(message);
        }
        return required;
    }

    internal bool IsKey => (Flags & FactsPropertyFlags.Key) != 0;
    internal bool IsOptional => (Flags & FactsPropertyFlags.Optional) != 0;
}
