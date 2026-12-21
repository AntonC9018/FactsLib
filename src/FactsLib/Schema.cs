using System.Reflection;
using FactsLib.Generated;
using FactsLib.Native;
using Microsoft.Data.Sqlite;

namespace FactsLib;

/// <summary>Declares input folders, partition key, and fact kinds before opening an engine.</summary>
public sealed class FactsBuilder
{
    private readonly SchemaModel _schema = new();
    private bool _opened;

    /// <summary>Declares a fact kind whose shape was generated via <see cref="FactKindAttribute" />.</summary>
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
        var kind = _schema.AddOrGetKind(kindName, typeof(TFact), shape);
        var builder = new ShapeBuilder();
        shape.Declare(builder);
        foreach (var prop in builder.Properties)
        {
            kind.AddProperty(prop.Name, prop.ClrType, prop.Descriptor, prop.Flags);
        }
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

    /// <summary>Declares the partition key type.</summary>
    public PartitionKey<TKey> PartitionKey<TKey>() where TKey : notnull
    {
        EnsureNotOpened();
        if (_schema.PartitionKey is not null)
        {
            throw new InvalidOperationException("A partition key has already been declared.");
        }

        var shape = PartitionKeyShape<TKey>.Registered;
        if (shape is not null)
        {
            var pk = _schema.SetPartitionKey(typeof(TKey), shape);
            var sb = new ShapeBuilder();
            shape.Declare(sb);
            foreach (var prop in sb.Properties)
            {
                pk.AddProperty(prop.Name, prop.ClrType, prop.Descriptor, FactsPropertyFlags.Key);
            }
            return new PartitionKey<TKey>(pk);
        }

        if (PropertyCodec.IsSupportedLeafType(typeof(TKey)))
        {
            var pk = _schema.SetPartitionKey(typeof(TKey), shape: null);
            pk.AddProperty("Value", typeof(TKey), PropertyCodec.Describe<TKey>(), FactsPropertyFlags.Key);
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

    /// <summary>Opens or creates the database described by <paramref name="connectionString" />.</summary>
    public async Task<FactsEngine> Open(string connectionString, CancellationToken ct)
    {
        ArgumentException.ThrowIfNullOrEmpty(connectionString);
        ct.ThrowIfCancellationRequested();

        var csb = new SqliteConnectionStringBuilder(connectionString);
        if (string.IsNullOrEmpty(csb.DataSource))
        {
            throw new ArgumentException(message: "Connection string must specify a Data Source.", paramName: nameof(connectionString));
        }

        var openMode = csb.Mode switch
        {
            SqliteOpenMode.ReadWriteCreate => FactsOpenMode.OpenOrCreate,
            SqliteOpenMode.ReadWrite => FactsOpenMode.OpenExisting,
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
        var password = csb.Password ?? string.Empty;
        var timeoutSeconds = Math.Max(val1: 0, val2: csb.DefaultTimeout);
        var busyTimeoutMs = checked((uint) timeoutSeconds * 1000u);

        _opened = true;
        _schema.Freeze();
        _schema.FinalizeAndValidate();

        var dataSource = csb.DataSource;
        return await Task.Run(
                () => OpenCore(
                    dataSource: dataSource,
                    password: password,
                    openMode: openMode,
                    busyTimeoutMs: busyTimeoutMs,
                    schema: _schema,
                    ct: ct),
                ct)
            .ConfigureAwait(false);
    }

    private void EnsureNotOpened()
    {
        if (_opened)
        {
            throw new InvalidOperationException("Cannot modify declarations after Open has been called.");
        }
    }

    private static unsafe FactsEngine OpenCore(
        string dataSource,
        string password,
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
                foreach (var prop in pk.Properties)
                {
                    var propBytes = NativeCall.ToUtf8Bytes(prop.Name);
                    fixed (byte* propPtr = propBytes)
                    {
                        var propText = NativeText.FromBytes(propPtr, propBytes.Length);
                        var propCode = NativeMethods.SchemaAddProperty(
                            nativeSchema,
                            kind: NativeMethods.PartitionKeyKind,
                            name: propText,
                            type: prop.Descriptor.Type,
                            keep: prop.Descriptor.Keep,
                            flags: (uint) prop.Flags,
                            property: out var propId,
                            error: out error);
                        NativeCall.ThrowIfError(propCode, in error);
                        prop.NativeId = propId;
                    }
                }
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
                kind.NativeId = kindId;

                foreach (var prop in kind.Properties)
                {
                    var propBytes = NativeCall.ToUtf8Bytes(prop.Name);
                    fixed (byte* propPtr = propBytes)
                    {
                        var propText = NativeText.FromBytes(propPtr, propBytes.Length);
                        var propCode = NativeMethods.SchemaAddProperty(
                            nativeSchema,
                            kind: kindId,
                            name: propText,
                            type: prop.Descriptor.Type,
                            keep: prop.Descriptor.Keep,
                            flags: (uint) prop.Flags,
                            property: out var propId,
                            error: out error);
                        NativeCall.ThrowIfError(propCode, in error);
                        prop.NativeId = propId;
                    }
                }
            }

            var pathBytes = NativeCall.ToUtf8Bytes(dataSource);
            var passwordBytes = NativeCall.ToUtf8Bytes(password);
            fixed (byte* pathPtr = pathBytes)
            {
                fixed (byte* passwordPtr = passwordBytes)
                {
                    var pathText = NativeText.FromBytes(pathPtr, pathBytes.Length);
                    var passwordText = NativeText.FromBytes(passwordPtr, passwordBytes.Length);
                    var openCode = NativeMethods.Open(
                        path: pathText,
                        password: passwordText,
                        mode: openMode,
                        busyTimeoutMs: busyTimeoutMs,
                        shuffleSeed: 0,
                        schema: nativeSchema,
                        engine: out var engineHandle,
                        needsMigrate: out var needsMigrate,
                        error: out error);
                    NativeCall.ThrowIfError(openCode, in error);
                    return new FactsEngine(engineHandle, schema, needsMigrate != 0);
                }
            }
        }
        finally
        {
            NativeMethods.SchemaFree(nativeSchema);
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
        var schema = RequireSchema();
        ArgumentException.ThrowIfNullOrEmpty(name);
        var nativeFlags = (flags & PropertyFlags.Key) != 0 ? FactsPropertyFlags.Key : FactsPropertyFlags.None;
        var prop = schema.AddProperty(name, typeof(T), PropertyCodec.Describe<T>(), nativeFlags);
        return new PropertyId<T>(schema, prop);
    }

    /// <summary>Adds an optional property to this kind.</summary>
    public OptionalPropertyId<T> AddOptionalProperty<T>(string name) where T : notnull
    {
        var schema = RequireSchema();
        ArgumentException.ThrowIfNullOrEmpty(name);
        var prop = schema.AddProperty(name, typeof(T), PropertyCodec.Describe<T>(), FactsPropertyFlags.Optional);
        return new OptionalPropertyId<T>(schema, prop);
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
        var schema = RequireSchema();
        ArgumentException.ThrowIfNullOrEmpty(name);
        var nativeFlags = (flags & PropertyFlags.Key) != 0 ? FactsPropertyFlags.Key : FactsPropertyFlags.None;
        var prop = schema.AddProperty(name, typeof(T), PropertyCodec.Describe<T>(), nativeFlags);
        return new PropertyId<TFact, T>(schema, prop);
    }

    /// <summary>Adds an optional property to this kind.</summary>
    public OptionalPropertyId<TFact, T> AddOptionalProperty<T>(string name) where T : notnull
    {
        var schema = RequireSchema();
        ArgumentException.ThrowIfNullOrEmpty(name);
        var prop = schema.AddProperty(name, typeof(T), PropertyCodec.Describe<T>(), FactsPropertyFlags.Optional);
        return new OptionalPropertyId<TFact, T>(schema, prop);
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

/// <summary>An untyped property identifier.</summary>
public readonly record struct PropertyId
{
    internal readonly KindSchema? Owner;
    internal readonly PropertySchema? Property;

    internal PropertyId(KindSchema owner, PropertySchema property)
    {
        Owner = owner;
        Property = property;
    }

    /// <summary>The declared name of the property.</summary>
    public string Name => Property?.Name ?? string.Empty;
}

/// <summary>A required property identifier with value type <typeparamref name="T" />.</summary>
public readonly record struct PropertyId<T> where T : notnull
{
    internal readonly KindSchema? Owner;
    internal readonly PropertySchema? Property;

    internal PropertyId(KindSchema owner, PropertySchema property)
    {
        Owner = owner;
        Property = property;
    }

    /// <summary>The declared name of the property.</summary>
    public string Name => Property?.Name ?? string.Empty;

    /// <summary>Converts to an untyped <see cref="PropertyId" />.</summary>
    public static implicit operator PropertyId(PropertyId<T> property)
    {
        if (property.Owner is null || property.Property is null)
        {
            return default;
        }
        return new PropertyId(property.Owner, property.Property);
    }

    internal PropertySchema RequireFor(KindSchema kind) =>
        KindSchema.ValidateProperty(owner: propertyOwner(this), property: Property, expected: kind);

    private static KindSchema? propertyOwner(PropertyId<T> p) => p.Owner;
}

/// <summary>An optional property identifier with value type <typeparamref name="T" />.</summary>
public readonly record struct OptionalPropertyId<T> where T : notnull
{
    internal readonly KindSchema? Owner;
    internal readonly PropertySchema? Property;

    internal OptionalPropertyId(KindSchema owner, PropertySchema property)
    {
        Owner = owner;
        Property = property;
    }

    /// <summary>The declared name of the property.</summary>
    public string Name => Property?.Name ?? string.Empty;

    /// <summary>Builds a filter matching facts where this property is missing.</summary>
    public Filter IsMissing()
    {
        if (Owner is null || Property is null)
        {
            throw new ArgumentException("PropertyId is not initialized.");
        }
        return Filter.Missing(Owner, Property);
    }

    /// <summary>Converts to an untyped <see cref="PropertyId" />.</summary>
    public static implicit operator PropertyId(OptionalPropertyId<T> property)
    {
        if (property.Owner is null || property.Property is null)
        {
            return default;
        }
        return new PropertyId(property.Owner, property.Property);
    }

    internal PropertySchema RequireFor(KindSchema kind) =>
        KindSchema.ValidateProperty(owner: Owner, property: Property, expected: kind);
}

/// <summary>A required property identifier on <typeparamref name="TFact" /> with value type <typeparamref name="T" />.</summary>
public readonly record struct PropertyId<TFact, T> where TFact : notnull where T : notnull
{
    internal readonly KindSchema? Owner;
    internal readonly PropertySchema? Property;

    internal PropertyId(KindSchema owner, PropertySchema property)
    {
        Owner = owner;
        Property = property;
    }

    /// <summary>The declared name of the property.</summary>
    public string Name => Property?.Name ?? string.Empty;

    /// <summary>Converts to <see cref="PropertyId{T}" />.</summary>
    public static implicit operator PropertyId<T>(PropertyId<TFact, T> property)
    {
        if (property.Owner is null || property.Property is null)
        {
            return default;
        }
        return new PropertyId<T>(property.Owner, property.Property);
    }

    /// <summary>Converts to an untyped <see cref="PropertyId" />.</summary>
    public static implicit operator PropertyId(PropertyId<TFact, T> property)
    {
        if (property.Owner is null || property.Property is null)
        {
            return default;
        }
        return new PropertyId(property.Owner, property.Property);
    }

    internal PropertySchema RequireFor(KindSchema kind) =>
        KindSchema.ValidateProperty(owner: Owner, property: Property, expected: kind);
}

/// <summary>An optional property identifier on <typeparamref name="TFact" /> with value type <typeparamref name="T" />.</summary>
public readonly record struct OptionalPropertyId<TFact, T> where TFact : notnull where T : notnull
{
    internal readonly KindSchema? Owner;
    internal readonly PropertySchema? Property;

    internal OptionalPropertyId(KindSchema owner, PropertySchema property)
    {
        Owner = owner;
        Property = property;
    }

    /// <summary>The declared name of the property.</summary>
    public string Name => Property?.Name ?? string.Empty;

    /// <summary>Builds a filter matching facts where this property is missing.</summary>
    public Filter<TFact> IsMissing()
    {
        if (Owner is null || Property is null)
        {
            throw new ArgumentException("PropertyId is not initialized.");
        }
        return Filter<TFact>.Missing(Owner, Property);
    }

    /// <summary>Converts to <see cref="OptionalPropertyId{T}" />.</summary>
    public static implicit operator OptionalPropertyId<T>(OptionalPropertyId<TFact, T> property)
    {
        if (property.Owner is null || property.Property is null)
        {
            return default;
        }
        return new OptionalPropertyId<T>(property.Owner, property.Property);
    }

    /// <summary>Converts to an untyped <see cref="PropertyId" />.</summary>
    public static implicit operator PropertyId(OptionalPropertyId<TFact, T> property)
    {
        if (property.Owner is null || property.Property is null)
        {
            return default;
        }
        return new PropertyId(property.Owner, property.Property);
    }

    internal PropertySchema RequireFor(KindSchema kind) =>
        KindSchema.ValidateProperty(owner: Owner, property: Property, expected: kind);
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
        if (Schema is null)
        {
            throw new InvalidOperationException("PartitionKey is not initialized.");
        }
        ArgumentException.ThrowIfNullOrEmpty(name);
        var prop = Schema.AddProperty(name, typeof(T), PropertyCodec.Describe<T>(), FactsPropertyFlags.Key);
        return new PropertyId<T>(Schema, prop);
    }

    /// <summary>Starts building a partition key value.</summary>
    public PartitionKeyBuilder NewKey()
    {
        if (Schema is null)
        {
            throw new InvalidOperationException("PartitionKey is not initialized.");
        }
        return new PartitionKeyBuilder(Schema);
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
        ArgumentNullException.ThrowIfNull(value);
        var prop = property.RequireFor(Schema);
        Buffer.SetValue(prop.Index, value);
        return this;
    }

    /// <summary>Copies a partition key property from an accessor.</summary>
    public PartitionKeyBuilder Set<T>(PropertyId<T> property, Accessor<T> value) where T : notnull
    {
        var prop = property.RequireFor(Schema);
        Buffer.SetAccessor(prop.Index, value);
        return this;
    }

    /// <summary>Sets a text partition key property.</summary>
    public PartitionKeyBuilder Set(PropertyId<string> property, ReadOnlySpan<char> value)
    {
        var prop = property.RequireFor(Schema);
        Buffer.SetRaw(prop.Index, FactValue.FromText(value));
        return this;
    }

    /// <summary>Sets a text partition key property from UTF-8 bytes.</summary>
    public PartitionKeyBuilder Set(PropertyId<string> property, ReadOnlySpan<byte> utf8)
    {
        var prop = property.RequireFor(Schema);
        Buffer.SetRaw(prop.Index, FactValue.FromTextBytes(utf8.ToArray()));
        return this;
    }

    /// <summary>Sets a bytes partition key property.</summary>
    public PartitionKeyBuilder Set(PropertyId<byte[]> property, ReadOnlySpan<byte> value)
    {
        var prop = property.RequireFor(Schema);
        Buffer.SetRaw(prop.Index, FactValue.FromBytes(value));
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
    private bool _frozen;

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
        if (folder.Index < 0 || folder.Index >= _inputFolders.Count)
        {
            var message = $"Input folder '{folder.Name}' does not belong to this engine.";
            throw new ArgumentException(message: message, paramName: paramName);
        }
        if (!ReferenceEquals(objA: _inputFolders[folder.Index], objB: folder))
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
            name: "<partition_key>",
            clrType: clrType,
            shape: shape,
            isPartitionKey: true);
        PartitionKey = pk;
        return pk;
    }

    internal KindSchema AddOrGetKind(string name, Type clrType, object shape)
    {
        if (_kindsByName.TryGetValue(name, out var existing))
        {
            if (existing.ClrType != clrType)
            {
                var message = $"Fact kind '{name}' is already declared with a different type.";
                throw new InvalidOperationException(message);
            }
            return existing;
        }
        return AddKind(name, clrType, shape);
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

    internal void FinalizeAndValidate()
    {
        foreach (var kind in _kinds)
        {
            kind.FinalizeAndValidate();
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
        string name,
        Type? clrType,
        object? shape,
        bool isPartitionKey)
    {
        OwnerSchema = ownerSchema;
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
    internal uint NativeId { get; set; }
    internal IReadOnlyList<PropertySchema> Properties => _properties;
    internal int[] KeyPropertyIndices => _keyPropertyIndices;

    internal PropertySchema AddProperty(
        string name,
        Type clrType,
        PropertyDescriptor descriptor,
        FactsPropertyFlags flags)
    {
        OwnerSchema.ThrowIfFrozen();
        if (_propertiesByName.ContainsKey(name))
        {
            var message = $"Property '{name}' is already declared on '{Name}'.";
            throw new InvalidOperationException(message);
        }
        var prop = new PropertySchema(_properties.Count, name, clrType, descriptor, flags);
        _properties.Add(prop);
        _propertiesByName.Add(name, prop);
        if ((flags & FactsPropertyFlags.Key) != 0)
        {
            Array.Resize(ref _keyPropertyIndices, _keyPropertyIndices.Length + 1);
            _keyPropertyIndices[^1] = prop.Index;
        }
        return prop;
    }

    internal bool TryGetProperty(string name, out PropertySchema property) =>
        _propertiesByName.TryGetValue(name, out property!);

    internal static PropertySchema ValidateProperty(
        KindSchema? owner,
        PropertySchema? property,
        KindSchema expected)
    {
        if (owner is null || property is null)
        {
            throw new ArgumentException("PropertyId is not initialized.");
        }
        if (!ReferenceEquals(objA: owner, objB: expected))
        {
            var message = $"Property '{property.Name}' belongs to kind '{owner.Name}', not '{expected.Name}'.";
            throw new ArgumentException(message);
        }
        return property;
    }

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
        if (PropertyCodec.IsSupportedLeafType(typeof(TKey)))
        {
            target.SetValue(0, key);
            return;
        }
        var message = $"Partition key has no writer for '{typeof(TKey).FullName}'.";
        throw new InvalidOperationException(message);
    }

    internal object ReadByHand(nint data, uint row)
    {
        if (_byHandCodec is null)
        {
            var message = $"Kind '{Name}' has no by-hand reader.";
            throw new InvalidOperationException(message);
        }
        return _byHandCodec.Read(data, row, OwnerSchema);
    }

    internal bool HasByHandReader => _byHandCodec is not null;
}

internal sealed class PropertySchema
{
    internal PropertySchema(
        int index,
        string name,
        Type clrType,
        PropertyDescriptor descriptor,
        FactsPropertyFlags flags)
    {
        Index = index;
        Name = name;
        ClrType = clrType;
        Descriptor = descriptor;
        Flags = flags;
        NativeId = (uint) index;
    }

    internal int Index { get; }
    internal uint NativeId { get; set; }
    internal string Name { get; }
    internal Type ClrType { get; }
    internal PropertyDescriptor Descriptor { get; }
    internal FactsPropertyFlags Flags { get; }
    internal bool IsKey => (Flags & FactsPropertyFlags.Key) != 0;
    internal bool IsOptional => (Flags & FactsPropertyFlags.Optional) != 0;
}

/// <summary>Reflection-based reader/writer for <see cref="FactsBuilder.AddKind{TFact}(string)" /> kinds.</summary>
internal sealed class ByHandFactCodec
{
    private const int MaxNestingDepth = 32;
    private readonly ObjectNode _root;

    private ByHandFactCodec(ObjectNode root)
    {
        _root = root;
    }

    internal static ByHandFactCodec Build(Type type, KindSchema kind)
    {
        var leafMap = new Dictionary<string, ExpectedLeaf>(StringComparer.Ordinal);
        var ancestors = new HashSet<Type>();
        var root = BuildNode(
            type,
            prefix: string.Empty,
            parentOptional: false,
            kind,
            leafMap,
            ancestors,
            depth: 0);

        var missing = new List<string>();
        foreach (var (path, expected) in leafMap)
        {
            if (!kind.TryGetProperty(path, out var declared))
            {
                missing.Add(path);
                continue;
            }
            if (declared.Descriptor != expected.Descriptor || declared.IsOptional != expected.IsOptional)
            {
                var message = $"Property '{path}' on kind '{kind.Name}' for type '{type.FullName}' does not match CLR member: expected ({expected.Descriptor.Type}, {expected.Descriptor.Keep}, optional={expected.IsOptional}), declared ({declared.Descriptor.Type}, {declared.Descriptor.Keep}, optional={declared.IsOptional}).";
                throw new ArgumentException(message);
            }
        }
        if (missing.Count > 0)
        {
            var message = $"Kind '{kind.Name}' for type '{type.FullName}' is missing property declarations for: {string.Join(separator: ", ", values: missing)}.";
            throw new InvalidOperationException(message);
        }

        return new ByHandFactCodec(root);
    }

    internal void Write(object instance, IShapeTarget target)
    {
        WriteNode(_root, instance, target);
    }

    internal object Read(nint data, uint row, SchemaModel schema)
    {
        return ReadNode(_root, data, row, schema)!;
    }

    private static void WriteNode(ObjectNode node, object? instance, IShapeTarget target)
    {
        if (instance is null)
        {
            SetNodeMissing(node, target);
            return;
        }
        foreach (var member in node.Members)
        {
            var value = member.Getter(instance);
            if (member.Leaf is not null)
            {
                if (value is null)
                {
                    target.SetMissing(member.Leaf.Index);
                }
                else
                {
                    target.SetValue(member.Leaf.Index, value);
                }
            }
            else if (member.Child is not null)
            {
                WriteNode(member.Child, value, target);
            }
        }
    }

    private static void SetNodeMissing(ObjectNode node, IShapeTarget target)
    {
        foreach (var member in node.Members)
        {
            if (member.Leaf is not null)
            {
                target.SetMissing(member.Leaf.Index);
            }
            else if (member.Child is not null)
            {
                SetNodeMissing(member.Child, target);
            }
        }
    }

    private static object? ReadNode(ObjectNode node, nint data, uint row, SchemaModel schema)
    {
        var args = new object?[node.CtorMembers.Length];
        for (var i = 0; i < node.CtorMembers.Length; i++)
        {
            args[i] = ReadMember(node.CtorMembers[i], data, row, schema);
        }
        object instance;
        if (node.Ctor is not null)
        {
            instance = node.Ctor.Invoke(args);
        }
        else
        {
            instance = Activator.CreateInstance(node.Type)!;
        }
        foreach (var binding in node.Setters)
        {
            var memberValue = ReadMember(binding.Member, data, row, schema);
            binding.Setter(arg1: instance, arg2: memberValue);
        }
        return instance;
    }

    private static object? ReadMember(MemberPlan member, nint data, uint row, SchemaModel schema)
    {
        if (member.Leaf is not null)
        {
            if (member.Leaf.IsOptional)
            {
                var optValue = PropertyCodec.ReadOptionalValueBoxed(
                    data,
                    row: row,
                    property: member.Leaf.NativeId,
                    member.Type,
                    schema);
                return optValue;
            }
            return PropertyCodec.ReadValueBoxed(
                data,
                row: row,
                property: member.Leaf.NativeId,
                member.Type,
                schema);
        }
        var child = member.Child!;
        if (member.IsOptional && !IsAnyLeafPresent(child, data, row))
        {
            return null;
        }
        var nodeValue = ReadNode(child, data, row, schema);
        return nodeValue;
    }

    private static bool IsAnyLeafPresent(ObjectNode node, nint data, uint row)
    {
        foreach (var member in node.Members)
        {
            if (member.Leaf is not null)
            {
                var present = PropertyCodec.IsPresent(
                    data,
                    row: row,
                    property: member.Leaf.NativeId,
                    member.Leaf.Descriptor.Type,
                    member.Leaf.Descriptor.Keep);
                if (present)
                {
                    return true;
                }
            }
            else if (member.Child is not null && IsAnyLeafPresent(member.Child, data, row))
            {
                return true;
            }
        }
        return false;
    }

    private static ObjectNode BuildNode(
        Type type,
        string prefix,
        bool parentOptional,
        KindSchema kind,
        Dictionary<string, ExpectedLeaf> leafMap,
        HashSet<Type> ancestors,
        int depth)
    {
        if (!ancestors.Add(type))
        {
            var message = $"Type '{type.FullName}' is recursive and cannot be used with AddKind.";
            throw new ArgumentException(message);
        }
        try
        {
            if (depth > MaxNestingDepth)
            {
                var message = $"Type '{type.FullName}' exceeds maximum nesting depth ({MaxNestingDepth}) for AddKind.";
                throw new ArgumentException(message);
            }

            var accessibleMembers = TypeMemberLayout.Collect(type);
            var ctor = TypeMemberLayout.SelectConstructor(type, accessibleMembers, out var ctorBindings);
            if (ctor is null && !type.IsValueType)
            {
                var message = $"Type '{type.FullName}' has no suitable public or internal constructor for AddKind.";
                throw new InvalidOperationException(message);
            }

            var nullability = new NullabilityInfoContext();
            var members = new List<MemberPlan>();
            var usedMembers = new HashSet<string>(StringComparer.Ordinal);
            var ctorMembers = new List<MemberPlan>();

            var plansByName = new Dictionary<string, MemberPlan>(StringComparer.Ordinal);
            foreach (var binding in ctorBindings)
            {
                if (plansByName.TryGetValue(binding.Member.Name, out var existingPlan))
                {
                    ctorMembers.Add(existingPlan);
                    continue;
                }
                usedMembers.Add(binding.Member.Name);
                var paramOptional = !binding.Parameter.ParameterType.IsValueType
                    && nullability.Create(binding.Parameter).ReadState == NullabilityState.Nullable;
                var plan = BuildMemberPlan(
                    binding.Member,
                    prefix,
                    parentOptional: parentOptional,
                    extraOptional: paramOptional,
                    kind,
                    leafMap,
                    nullability,
                    ancestors,
                    depth);
                plansByName.Add(binding.Member.Name, plan);
                members.Add(plan);
                ctorMembers.Add(plan);
            }

            var setters = new List<SetterBinding>();
            foreach (var member in accessibleMembers.Values)
            {
                if (usedMembers.Contains(member.Name) || !member.IsSettable)
                {
                    continue;
                }
                var plan = BuildMemberPlan(
                    member,
                    prefix,
                    parentOptional: parentOptional,
                    extraOptional: false,
                    kind,
                    leafMap,
                    nullability,
                    ancestors,
                    depth);
                members.Add(plan);
                setters.Add(new SetterBinding(plan, member.SetValue));
            }

            return new ObjectNode(type, ctor, Members: [.. members], CtorMembers: [.. ctorMembers], [.. setters]);
        }
        finally
        {
            ancestors.Remove(type);
        }
    }

    private static MemberPlan BuildMemberPlan(
        AccessibleMember member,
        string prefix,
        bool parentOptional,
        bool extraOptional,
        KindSchema kind,
        Dictionary<string, ExpectedLeaf> leafMap,
        NullabilityInfoContext nullability,
        HashSet<Type> ancestors,
        int depth)
    {
        var path = member.Name;
        if (!string.IsNullOrEmpty(prefix))
        {
            path = $"{prefix}.{member.Name}";
        }
        var isNullableValue = Nullable.GetUnderlyingType(member.Type) is not null;
        var isNullableRef = member.IsNullableReference(nullability);
        var isOptional = parentOptional || extraOptional;
        if (isNullableValue || isNullableRef)
        {
            isOptional = true;
        }

        var nonNullType = Nullable.GetUnderlyingType(member.Type) ?? member.Type;
        if (PropertyCodec.IsSupportedLeafType(nonNullType))
        {
            kind.TryGetProperty(path, out var schemaProp);
            leafMap[path] = new ExpectedLeaf(PropertyCodec.Describe(nonNullType), isOptional);
            return new MemberPlan(
                Name: member.Name,
                Type: member.Type,
                IsOptional: isOptional,
                Getter: member.GetValue,
                Leaf: schemaProp,
                Child: null);
        }

        var child = BuildNode(nonNullType, path, isOptional, kind, leafMap, ancestors, depth + 1);
        return new MemberPlan(
            Name: member.Name,
            Type: member.Type,
            IsOptional: isOptional,
            Getter: member.GetValue,
            Leaf: null,
            Child: child);
    }

    private readonly record struct ExpectedLeaf(PropertyDescriptor Descriptor, bool IsOptional);

    private readonly record struct SetterBinding(MemberPlan Member, Action<object, object?> Setter);

    private sealed record ObjectNode(
        Type Type,
        ConstructorInfo? Ctor,
        MemberPlan[] Members,
        MemberPlan[] CtorMembers,
        SetterBinding[] Setters);

    private sealed record MemberPlan(
        string Name,
        Type Type,
        bool IsOptional,
        Func<object, object?> Getter,
        PropertySchema? Leaf,
        ObjectNode? Child);
}
