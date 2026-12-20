using System.ComponentModel;
using System.Runtime.CompilerServices;
using FactsLib.Generated;
using FactsLib.Native;

namespace FactsLib;

internal sealed class FactRowBuffer : IShapeTarget
{
    private readonly KindSchema _kind;
    private readonly FactValue[] _values;

    internal FactRowBuffer(KindSchema kind)
    {
        _kind = kind;
        _values = new FactValue[kind.Properties.Count];
    }

    internal FactRowBuffer(KindSchema kind, FactValue[] values)
    {
        _kind = kind;
        _values = values;
    }

    internal KindSchema Kind => _kind;

    public void SetMissing(int propertyIndex)
    {
        _values[propertyIndex] = FactValue.Missing;
    }

    public void SetValue<T>(int propertyIndex, T value)
    {
        if (value is null)
        {
            _values[propertyIndex] = FactValue.Missing;
            return;
        }
        _values[propertyIndex] = PropertyCodec.BoxValueObject(value);
    }

    public void SetAccessor<T>(int propertyIndex, Accessor<T> accessor) where T : notnull
    {
        _values[propertyIndex] = PropertyCodec.BoxAccessor(accessor);
    }

    internal void SetRaw(int propertyIndex, in FactValue value)
    {
        _values[propertyIndex] = value;
    }

    internal void WriteFactToBatch(nint batch)
    {
        NativeCall.ThrowIfErrorCode(NativeMethods.BatchAdd(batch, _kind.NativeId));
        for (var i = 0; i < _values.Length; i++)
        {
            PropertyCodec.WriteBatchValue(batch, _kind.Properties[i].NativeId, in _values[i]);
        }
    }

    internal void WritePartitionKeyToBatch(nint batch)
    {
        NativeCall.ThrowIfErrorCode(NativeMethods.BatchAdd(batch, NativeMethods.PartitionKeyKind));
        for (var i = 0; i < _values.Length; i++)
        {
            PropertyCodec.WriteBatchValue(batch, _kind.Properties[i].NativeId, in _values[i]);
        }
    }

    internal void WriteKeyToBatch(nint batch)
    {
        NativeCall.ThrowIfErrorCode(NativeMethods.BatchAdd(batch, _kind.NativeId));
        foreach (var keyIndex in _kind.KeyPropertyIndices)
        {
            PropertyCodec.WriteBatchValue(batch, _kind.Properties[keyIndex].NativeId, in _values[keyIndex]);
        }
    }

    internal KeyData SnapshotKey()
    {
        var keyIndices = _kind.KeyPropertyIndices;
        var values = new FactValue[keyIndices.Length];
        for (var i = 0; i < keyIndices.Length; i++)
        {
            values[i] = _values[keyIndices[i]];
        }
        return new KeyData(_kind, _kind.ClrType, values);
    }
}

internal sealed class KeyData : IShapeTarget
{
    private readonly List<FactValue> _values;

    internal KeyData(KindSchema? kind, Type? factType, FactValue[] values)
    {
        Kind = kind;
        FactType = factType;
        _values = [.. values];
    }

    private KeyData(Type factType)
    {
        FactType = factType;
        _values = [];
    }

    internal KindSchema? Kind { get; }
    internal Type? FactType { get; }

    internal static KeyData Capture<TFact, TKey>(TKey key, KeyShape<TKey> shape)
        where TFact : notnull where TKey : notnull
    {
        var data = new KeyData(typeof(TFact));
        shape.Write(key, new ShapeWriter(data));
        return data;
    }

    public void SetMissing(int propertyIndex)
    {
        EnsureCapacity(propertyIndex);
        _values[propertyIndex] = FactValue.Missing;
    }

    public void SetValue<T>(int propertyIndex, T value)
    {
        EnsureCapacity(propertyIndex);
        if (value is null)
        {
            _values[propertyIndex] = FactValue.Missing;
            return;
        }
        _values[propertyIndex] = PropertyCodec.BoxValueObject(value);
    }

    public void SetAccessor<T>(int propertyIndex, Accessor<T> accessor) where T : notnull
    {
        EnsureCapacity(propertyIndex);
        _values[propertyIndex] = PropertyCodec.BoxAccessor(accessor);
    }

    internal void WriteToBatch(SchemaModel schema, nint batch)
    {
        var kind = Kind;
        if (kind is null)
        {
            if (FactType is null || !schema.TryGetKindByType(FactType, out kind))
            {
                var message = $"Type '{FactType?.FullName}' is not a declared fact kind on this engine.";
                throw new ArgumentException(message);
            }
        }
        else if (!ReferenceEquals(objA: kind.OwnerSchema, objB: schema))
        {
            var message = $"Fact kind '{kind.Name}' does not belong to this engine.";
            throw new ArgumentException(message);
        }

        var code = NativeMethods.BatchAdd(batch: batch, kind: kind.NativeId);
        NativeCall.ThrowIfErrorCode(code);
        var keyIndices = kind.KeyPropertyIndices;
        for (var i = 0; i < keyIndices.Length && i < _values.Count; i++)
        {
            var propertyId = kind.Properties[keyIndices[i]].NativeId;
            PropertyCodec.WriteBatchValue(batch, propertyId, _values[i]);
        }
    }

    private void EnsureCapacity(int index)
    {
        while (_values.Count <= index)
        {
            _values.Add(FactValue.Missing);
        }
    }
}

internal sealed class BatchRowTarget : IShapeTarget
{
    private readonly nint _batch;
    private readonly KindSchema _kind;

    internal BatchRowTarget(nint batch, KindSchema kind)
    {
        _batch = batch;
        _kind = kind;
    }

    public void SetMissing(int propertyIndex)
    {
    }

    public void SetValue<T>(int propertyIndex, T value)
    {
        if (value is null)
        {
            return;
        }
        var propertyId = _kind.Properties[propertyIndex].NativeId;
        PropertyCodec.WriteBatchValueDirect(_batch, propertyId, value);
    }

    public void SetAccessor<T>(int propertyIndex, Accessor<T> accessor) where T : notnull
    {
        PropertyCodec.WriteBatchAccessor(_batch, _kind.Properties[propertyIndex].NativeId, accessor);
    }
}

internal interface IRetractableKey
{
    void WriteToBatch(SchemaModel schema, nint batch);
}

/// <summary>A fact being filled in by hand. Copies every value it is given.</summary>
[CodingRules.ConfigurationBuilder]
public readonly struct Fact
{
    internal readonly FactRowBuffer? Buffer;

    internal Fact(KindSchema kind)
    {
        Buffer = new FactRowBuffer(kind);
    }

    internal Fact(FactRowBuffer buffer)
    {
        Buffer = buffer;
    }

    /// <summary>The fact kind of this fact.</summary>
    public FactKind Kind
    {
        get
        {
            if (Buffer is null)
            {
                return default;
            }
            return new FactKind(Buffer.Kind);
        }
    }

    internal FactRowBuffer RequireBuffer()
    {
        if (Buffer is null)
        {
            throw new ArgumentException("Fact is not initialized.");
        }
        return Buffer;
    }

    /// <summary>Sets a required property value.</summary>
    public Fact Set<T>(PropertyId<T> property, T value) where T : notnull
    {
        ArgumentNullException.ThrowIfNull(value);
        var buffer = RequireBuffer();
        var prop = property.RequireFor(buffer.Kind);
        buffer.SetValue(prop.Index, value);
        return this;
    }

    /// <summary>Copies a required property value from an accessor.</summary>
    public Fact Set<T>(PropertyId<T> property, Accessor<T> value) where T : notnull
    {
        var buffer = RequireBuffer();
        var prop = property.RequireFor(buffer.Kind);
        buffer.SetAccessor(prop.Index, value);
        return this;
    }

    /// <summary>Sets an optional value-type property, or clears it when <c>null</c>.</summary>
    [OverloadResolutionPriority(1)]
    public Fact Set<T>(OptionalPropertyId<T> property, T? value) where T : struct
    {
        var buffer = RequireBuffer();
        var prop = property.RequireFor(buffer.Kind);
        if (value is { } v)
        {
            buffer.SetValue(prop.Index, v);
        }
        else
        {
            buffer.SetMissing(prop.Index);
        }
        return this;
    }

    /// <summary>Sets an optional reference-type property, or clears it when <c>null</c>.</summary>
    [OverloadResolutionPriority(1)]
    public Fact Set<T>(OptionalPropertyId<T> property, T? value) where T : class
    {
        var buffer = RequireBuffer();
        var prop = property.RequireFor(buffer.Kind);
        if (value is not null)
        {
            buffer.SetValue(prop.Index, value);
        }
        else
        {
            buffer.SetMissing(prop.Index);
        }
        return this;
    }

    /// <summary>Copies an optional property from an accessor, or clears it when <c>null</c>.</summary>
    public Fact Set<T>(OptionalPropertyId<T> property, Accessor<T>? value) where T : notnull
    {
        var buffer = RequireBuffer();
        var prop = property.RequireFor(buffer.Kind);
        if (value is { } accessor)
        {
            buffer.SetAccessor(prop.Index, accessor);
        }
        else
        {
            buffer.SetMissing(prop.Index);
        }
        return this;
    }

    /// <summary>Sets a required text property.</summary>
    public Fact Set(PropertyId<string> property, ReadOnlySpan<char> value)
    {
        var buffer = RequireBuffer();
        var prop = property.RequireFor(buffer.Kind);
        buffer.SetRaw(prop.Index, FactValue.FromText(value));
        return this;
    }

    /// <summary>Sets a required text property from UTF-8 bytes.</summary>
    public Fact Set(PropertyId<string> property, ReadOnlySpan<byte> utf8)
    {
        var buffer = RequireBuffer();
        var prop = property.RequireFor(buffer.Kind);
        buffer.SetRaw(prop.Index, FactValue.FromTextBytes(utf8.ToArray()));
        return this;
    }

    /// <summary>Sets a required bytes property.</summary>
    public Fact Set(PropertyId<byte[]> property, ReadOnlySpan<byte> value)
    {
        var buffer = RequireBuffer();
        var prop = property.RequireFor(buffer.Kind);
        buffer.SetRaw(prop.Index, FactValue.FromBytes(value.ToArray()));
        return this;
    }

    /// <summary>Sets an optional text property.</summary>
    public Fact Set(OptionalPropertyId<string> property, ReadOnlySpan<char> value)
    {
        var buffer = RequireBuffer();
        var prop = property.RequireFor(buffer.Kind);
        buffer.SetRaw(prop.Index, FactValue.FromText(value));
        return this;
    }

    /// <summary>Sets an optional text property from UTF-8 bytes.</summary>
    public Fact Set(OptionalPropertyId<string> property, ReadOnlySpan<byte> utf8)
    {
        var buffer = RequireBuffer();
        var prop = property.RequireFor(buffer.Kind);
        buffer.SetRaw(prop.Index, FactValue.FromTextBytes(utf8.ToArray()));
        return this;
    }

    /// <summary>Sets an optional bytes property.</summary>
    public Fact Set(OptionalPropertyId<byte[]> property, ReadOnlySpan<byte> value)
    {
        var buffer = RequireBuffer();
        var prop = property.RequireFor(buffer.Kind);
        buffer.SetRaw(prop.Index, FactValue.FromBytes(value.ToArray()));
        return this;
    }
}

/// <summary>A fact of <typeparamref name="TFact" /> with optional extra properties.</summary>
[CodingRules.ConfigurationBuilder]
public readonly struct Fact<TFact> where TFact : notnull
{
    internal readonly FactRowBuffer? Buffer;

    internal Fact(FactRowBuffer buffer)
    {
        Buffer = buffer;
    }

    internal FactRowBuffer RequireBuffer()
    {
        if (Buffer is null)
        {
            var message = $"Fact<{typeof(TFact).Name}> is not initialized.";
            throw new ArgumentException(message);
        }
        return Buffer;
    }

    /// <summary>Sets a required property value.</summary>
    public Fact<TFact> Set<T>(PropertyId<TFact, T> property, T value) where T : notnull
    {
        ArgumentNullException.ThrowIfNull(value);
        var buffer = RequireBuffer();
        var prop = property.RequireFor(buffer.Kind);
        buffer.SetValue(prop.Index, value);
        return this;
    }

    /// <summary>Copies a required property value from an accessor.</summary>
    public Fact<TFact> Set<T>(PropertyId<TFact, T> property, Accessor<T> value) where T : notnull
    {
        var buffer = RequireBuffer();
        var prop = property.RequireFor(buffer.Kind);
        buffer.SetAccessor(prop.Index, value);
        return this;
    }

    /// <summary>Sets an optional value-type property, or clears it when <c>null</c>.</summary>
    [OverloadResolutionPriority(1)]
    public Fact<TFact> Set<T>(OptionalPropertyId<TFact, T> property, T? value) where T : struct
    {
        var buffer = RequireBuffer();
        var prop = property.RequireFor(buffer.Kind);
        if (value is { } v)
        {
            buffer.SetValue(prop.Index, v);
        }
        else
        {
            buffer.SetMissing(prop.Index);
        }
        return this;
    }

    /// <summary>Sets an optional reference-type property, or clears it when <c>null</c>.</summary>
    [OverloadResolutionPriority(1)]
    public Fact<TFact> Set<T>(OptionalPropertyId<TFact, T> property, T? value) where T : class
    {
        var buffer = RequireBuffer();
        var prop = property.RequireFor(buffer.Kind);
        if (value is not null)
        {
            buffer.SetValue(prop.Index, value);
        }
        else
        {
            buffer.SetMissing(prop.Index);
        }
        return this;
    }

    /// <summary>Copies an optional property from an accessor, or clears it when <c>null</c>.</summary>
    public Fact<TFact> Set<T>(OptionalPropertyId<TFact, T> property, Accessor<T>? value) where T : notnull
    {
        var buffer = RequireBuffer();
        var prop = property.RequireFor(buffer.Kind);
        if (value is { } accessor)
        {
            buffer.SetAccessor(prop.Index, accessor);
        }
        else
        {
            buffer.SetMissing(prop.Index);
        }
        return this;
    }

    /// <summary>Sets a required text property.</summary>
    public Fact<TFact> Set(PropertyId<TFact, string> property, ReadOnlySpan<char> value)
    {
        var buffer = RequireBuffer();
        var prop = property.RequireFor(buffer.Kind);
        buffer.SetRaw(prop.Index, FactValue.FromText(value));
        return this;
    }

    /// <summary>Sets a required text property from UTF-8 bytes.</summary>
    public Fact<TFact> Set(PropertyId<TFact, string> property, ReadOnlySpan<byte> utf8)
    {
        var buffer = RequireBuffer();
        var prop = property.RequireFor(buffer.Kind);
        buffer.SetRaw(prop.Index, FactValue.FromTextBytes(utf8.ToArray()));
        return this;
    }

    /// <summary>Sets a required bytes property.</summary>
    public Fact<TFact> Set(PropertyId<TFact, byte[]> property, ReadOnlySpan<byte> value)
    {
        var buffer = RequireBuffer();
        var prop = property.RequireFor(buffer.Kind);
        buffer.SetRaw(prop.Index, FactValue.FromBytes(value.ToArray()));
        return this;
    }

    /// <summary>Sets an optional text property.</summary>
    public Fact<TFact> Set(OptionalPropertyId<TFact, string> property, ReadOnlySpan<char> value)
    {
        var buffer = RequireBuffer();
        var prop = property.RequireFor(buffer.Kind);
        buffer.SetRaw(prop.Index, FactValue.FromText(value));
        return this;
    }

    /// <summary>Sets an optional text property from UTF-8 bytes.</summary>
    public Fact<TFact> Set(OptionalPropertyId<TFact, string> property, ReadOnlySpan<byte> utf8)
    {
        var buffer = RequireBuffer();
        var prop = property.RequireFor(buffer.Kind);
        buffer.SetRaw(prop.Index, FactValue.FromTextBytes(utf8.ToArray()));
        return this;
    }

    /// <summary>Sets an optional bytes property.</summary>
    public Fact<TFact> Set(OptionalPropertyId<TFact, byte[]> property, ReadOnlySpan<byte> value)
    {
        var buffer = RequireBuffer();
        var prop = property.RequireFor(buffer.Kind);
        buffer.SetRaw(prop.Index, FactValue.FromBytes(value.ToArray()));
        return this;
    }

    /// <summary>Converts to an untyped <see cref="Fact" />.</summary>
    public static implicit operator Fact(Fact<TFact> fact)
    {
        if (fact.Buffer is null)
        {
            return default;
        }
        return new Fact(fact.Buffer);
    }
}

/// <summary>A fact key. Only the library can implement this interface.</summary>
public interface IFactKey
{
    internal void Write();
}

/// <summary>A key identifying a fact of kind <typeparamref name="TFact" />.</summary>
public interface IFactKey<TFact> : IFactKey where TFact : notnull;

/// <summary>A strongly typed fact key holding its key value.</summary>
public readonly struct FactKey<TFact, TKey> : IFactKey<TFact>, IRetractableKey
    where TFact : notnull where TKey : notnull
{
    private readonly KeyShape<TKey>? _shape;

    internal FactKey(TKey value, KeyShape<TKey> shape)
    {
        Value = value;
        _shape = shape;
    }

    /// <summary>The key value.</summary>
    public TKey Value { get; }

    void IFactKey.Write()
    {
    }

    void IRetractableKey.WriteToBatch(SchemaModel schema, nint batch)
    {
        if (_shape is null)
        {
            var message = $"FactKey<{typeof(TFact).Name}, {typeof(TKey).Name}> is not initialized.";
            throw new ArgumentException(message);
        }
        if (!schema.TryGetKindByType(typeof(TFact), out var kind))
        {
            var message = $"Type '{typeof(TFact).FullName}' is not a declared fact kind on this engine.";
            throw new ArgumentException(message);
        }
        var code = NativeMethods.BatchAdd(batch: batch, kind: kind.NativeId);
        NativeCall.ThrowIfErrorCode(code);
        var target = new BatchRowTarget(batch, kind);
        _shape.Write(Value, new ShapeWriter(target, kind.KeyPropertyIndices));
    }

    private KeyData Snapshot()
    {
        if (_shape is null)
        {
            var message = $"FactKey<{typeof(TFact).Name}, {typeof(TKey).Name}> is not initialized.";
            throw new ArgumentException(message);
        }
        return KeyData.Capture<TFact, TKey>(Value, _shape);
    }

    /// <summary>Snapshots the key into a <see cref="FactKey{TFact}" />.</summary>
    public static implicit operator FactKey<TFact>(FactKey<TFact, TKey> key)
    {
        if (key._shape is null)
        {
            return default;
        }
        return new FactKey<TFact>(key.Snapshot());
    }

    /// <summary>Snapshots the key into an untyped <see cref="FactKey" />.</summary>
    public static implicit operator FactKey(FactKey<TFact, TKey> key)
    {
        if (key._shape is null)
        {
            return default;
        }
        return new FactKey(key.Snapshot());
    }
}

/// <summary>A snapshotted key identifying a fact of kind <typeparamref name="TFact" />.</summary>
public readonly struct FactKey<TFact> : IFactKey<TFact>, IRetractableKey where TFact : notnull
{
    private readonly KeyData? _data;

    internal FactKey(KeyData data)
    {
        _data = data;
    }

    void IFactKey.Write()
    {
    }

    void IRetractableKey.WriteToBatch(SchemaModel schema, nint batch)
    {
        if (_data is null)
        {
            var message = $"FactKey<{typeof(TFact).Name}> is not initialized.";
            throw new ArgumentException(message);
        }
        _data.WriteToBatch(schema, batch);
    }

    /// <summary>Converts to an untyped <see cref="FactKey" />.</summary>
    public static implicit operator FactKey(FactKey<TFact> key)
    {
        if (key._data is null)
        {
            return default;
        }
        return new FactKey(key._data);
    }
}

/// <summary>A snapshotted untyped fact key.</summary>
public readonly struct FactKey : IFactKey, IRetractableKey
{
    private readonly KeyData? _data;

    internal FactKey(KeyData data)
    {
        _data = data;
    }

    /// <summary>The fact kind of this key.</summary>
    public FactKind Kind
    {
        get
        {
            if (_data?.Kind is null)
            {
                return default;
            }
            return new FactKind(_data.Kind);
        }
    }

    void IFactKey.Write()
    {
    }

    void IRetractableKey.WriteToBatch(SchemaModel schema, nint batch)
    {
        if (_data is null)
        {
            throw new ArgumentException("FactKey is not initialized.");
        }
        _data.WriteToBatch(schema, batch);
    }
}

/// <summary>Builds a key for an untyped fact kind. Key properties are never optional.</summary>
public sealed class FactKeyBuilder : IFactKey, IRetractableKey
{
    internal readonly KindSchema Schema;
    internal readonly FactRowBuffer Buffer;

    internal FactKeyBuilder(KindSchema schema)
    {
        Schema = schema;
        Buffer = new FactRowBuffer(schema);
    }

    /// <summary>Sets a key property value.</summary>
    public FactKeyBuilder Set<T>(PropertyId<T> property, T value) where T : notnull
    {
        ArgumentNullException.ThrowIfNull(value);
        var prop = RequireKeyProperty(property.RequireFor(Schema));
        Buffer.SetValue(prop.Index, value);
        return this;
    }

    /// <summary>Copies a key property value from an accessor.</summary>
    public FactKeyBuilder Set<T>(PropertyId<T> property, Accessor<T> value) where T : notnull
    {
        var prop = RequireKeyProperty(property.RequireFor(Schema));
        Buffer.SetAccessor(prop.Index, value);
        return this;
    }

    /// <summary>Sets a text key property value.</summary>
    public FactKeyBuilder Set(PropertyId<string> property, ReadOnlySpan<char> value)
    {
        var prop = RequireKeyProperty(property.RequireFor(Schema));
        Buffer.SetRaw(prop.Index, FactValue.FromText(value));
        return this;
    }

    /// <summary>Sets a text key property value from UTF-8 bytes.</summary>
    public FactKeyBuilder Set(PropertyId<string> property, ReadOnlySpan<byte> utf8)
    {
        var prop = RequireKeyProperty(property.RequireFor(Schema));
        Buffer.SetRaw(prop.Index, FactValue.FromTextBytes(utf8.ToArray()));
        return this;
    }

    /// <summary>Sets a bytes key property value.</summary>
    public FactKeyBuilder Set(PropertyId<byte[]> property, ReadOnlySpan<byte> value)
    {
        var prop = RequireKeyProperty(property.RequireFor(Schema));
        Buffer.SetRaw(prop.Index, FactValue.FromBytes(value.ToArray()));
        return this;
    }

    void IFactKey.Write()
    {
    }

    void IRetractableKey.WriteToBatch(SchemaModel schema, nint batch)
    {
        if (!ReferenceEquals(objA: Schema.OwnerSchema, objB: schema))
        {
            var message = $"Fact kind '{Schema.Name}' does not belong to this engine.";
            throw new ArgumentException(message);
        }
        Buffer.WriteKeyToBatch(batch);
    }

    /// <summary>Snapshots the builder into an untyped <see cref="FactKey" />.</summary>
    public static implicit operator FactKey(FactKeyBuilder key) =>
        new(key.Buffer.SnapshotKey());

    internal static PropertySchema RequireKeyProperty(PropertySchema prop)
    {
        if (!prop.IsKey)
        {
            var message = $"Property '{prop.Name}' is not a key property.";
            throw new ArgumentException(message);
        }
        return prop;
    }
}

/// <summary>Builds a key for a fact kind bound to <typeparamref name="TFact" />.</summary>
public sealed class FactKeyBuilder<TFact> : IFactKey<TFact>, IRetractableKey where TFact : notnull
{
    internal readonly KindSchema Schema;
    internal readonly FactRowBuffer Buffer;

    internal FactKeyBuilder(KindSchema schema)
    {
        Schema = schema;
        Buffer = new FactRowBuffer(schema);
    }

    /// <summary>Sets a key property value.</summary>
    public FactKeyBuilder<TFact> Set<T>(PropertyId<TFact, T> property, T value) where T : notnull
    {
        ArgumentNullException.ThrowIfNull(value);
        var prop = FactKeyBuilder.RequireKeyProperty(property.RequireFor(Schema));
        Buffer.SetValue(prop.Index, value);
        return this;
    }

    /// <summary>Copies a key property value from an accessor.</summary>
    public FactKeyBuilder<TFact> Set<T>(PropertyId<TFact, T> property, Accessor<T> value) where T : notnull
    {
        var prop = FactKeyBuilder.RequireKeyProperty(property.RequireFor(Schema));
        Buffer.SetAccessor(prop.Index, value);
        return this;
    }

    /// <summary>Sets a text key property value.</summary>
    public FactKeyBuilder<TFact> Set(PropertyId<TFact, string> property, ReadOnlySpan<char> value)
    {
        var prop = FactKeyBuilder.RequireKeyProperty(property.RequireFor(Schema));
        Buffer.SetRaw(prop.Index, FactValue.FromText(value));
        return this;
    }

    /// <summary>Sets a text key property value from UTF-8 bytes.</summary>
    public FactKeyBuilder<TFact> Set(PropertyId<TFact, string> property, ReadOnlySpan<byte> utf8)
    {
        var prop = FactKeyBuilder.RequireKeyProperty(property.RequireFor(Schema));
        Buffer.SetRaw(prop.Index, FactValue.FromTextBytes(utf8.ToArray()));
        return this;
    }

    /// <summary>Sets a bytes key property value.</summary>
    public FactKeyBuilder<TFact> Set(PropertyId<TFact, byte[]> property, ReadOnlySpan<byte> value)
    {
        var prop = FactKeyBuilder.RequireKeyProperty(property.RequireFor(Schema));
        Buffer.SetRaw(prop.Index, FactValue.FromBytes(value.ToArray()));
        return this;
    }

    void IFactKey.Write()
    {
    }

    void IRetractableKey.WriteToBatch(SchemaModel schema, nint batch)
    {
        if (!ReferenceEquals(objA: Schema.OwnerSchema, objB: schema))
        {
            var message = $"Fact kind '{Schema.Name}' does not belong to this engine.";
            throw new ArgumentException(message);
        }
        Buffer.WriteKeyToBatch(batch);
    }

    /// <summary>Snapshots the builder into a typed <see cref="FactKey{TFact}" />.</summary>
    public static implicit operator FactKey<TFact>(FactKeyBuilder<TFact> key) =>
        new(key.Buffer.SnapshotKey());

    /// <summary>Snapshots the builder into an untyped <see cref="FactKey" />.</summary>
    public static implicit operator FactKey(FactKeyBuilder<TFact> key) =>
        new(key.Buffer.SnapshotKey());
}

/// <summary>For query lambdas: reads a property that the fact class does not have.</summary>
public static class Facts
{
    /// <summary>Reads a required extra property inside a query expression.</summary>
    public static T GetValue<TFact, T>(TFact fact, PropertyId<TFact, T> property)
        where TFact : notnull where T : notnull =>
        throw new InvalidOperationException("Facts.GetValue can only be used inside a QueryCurrent expression.");
}

/// <summary>Extension methods on <see cref="Facts" /> for optional value-type properties.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public static class OptionalStructFacts
{
    extension(Facts)
    {
        /// <summary>Reads an optional value-type extra property inside a query expression.</summary>
        public static T? GetValue<TFact, T>(TFact fact, OptionalPropertyId<TFact, T> property)
            where TFact : notnull where T : struct =>
            throw new InvalidOperationException("Facts.GetValue can only be used inside a QueryCurrent expression.");
    }
}

/// <summary>Extension methods on <see cref="Facts" /> for optional reference-type properties.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public static class OptionalClassFacts
{
    extension(Facts)
    {
        /// <summary>Reads an optional reference-type extra property inside a query expression.</summary>
        public static T? GetValue<TFact, T>(TFact fact, OptionalPropertyId<TFact, T> property)
            where TFact : notnull where T : class =>
            throw new InvalidOperationException("Facts.GetValue can only be used inside a QueryCurrent expression.");
    }
}
