using System.ComponentModel;
using System.Runtime.CompilerServices;
using FactsLib.Generated;
using FactsLib.Native;

namespace FactsLib;

internal sealed class FactRowBuffer : IShapeTarget
{
    private readonly KindSchema _kind;
    private readonly FactValue[] _values;
    private readonly bool _keyOnly; // Refuses to set properties that are not part of the key.

    internal FactRowBuffer(KindSchema kind, bool keyOnly = false)
    {
        _kind = kind;
        _values = new FactValue[kind.Properties.Count];
        _keyOnly = keyOnly;
    }

    internal KindSchema Kind => _kind;

    void IShapeTarget.SetMissing(int propertyIndex) => _values[propertyIndex] = FactValue.Missing;

    void IShapeTarget.SetValue<T>(int propertyIndex, T value) =>
        _values[propertyIndex] = PropertyCodec.ToFactValue(value);

    void IShapeTarget.SetAccessor<T>(int propertyIndex, Accessor<T> accessor) =>
        _values[propertyIndex] = accessor.ToFactValue();

    internal void Set<T>(PropertySchema? property, T value)
    {
        ArgumentNullException.ThrowIfNull(value);
        SlotOf(property) = PropertyCodec.ToFactValue(value);
    }

    internal void SetFrom<T>(PropertySchema? property, Accessor<T> value) where T : notnull =>
        SlotOf(property) = value.ToFactValue();

    internal void SetText(PropertySchema? property, ReadOnlySpan<char> value) =>
        SlotOf(property) = FactValue.FromText(value);

    /// <summary>Sets UTF-8 text or bytes.</summary>
    internal void SetBytes(PropertySchema? property, ReadOnlySpan<byte> value) =>
        SlotOf(property) = FactValue.FromBytes(value);

    /// <summary>Sets a property, or clears it when the value is <c>null</c>.</summary>
    internal void SetOptional<T>(PropertySchema? property, T value) =>
        SlotOf(property) = PropertyCodec.ToFactValue(value);

    /// <summary>Copies a property, or clears it when the accessor is <c>null</c>.</summary>
    internal void SetOptionalFrom<T>(PropertySchema? property, Accessor<T>? value) where T : notnull =>
        SlotOf(property) = value?.ToFactValue() ?? FactValue.Missing;

    private ref FactValue SlotOf(PropertySchema? property)
    {
        var required = PropertySchema.Require(property, _kind);
        if (_keyOnly && !required.IsKey)
        {
            var message = $"Property '{required.Name}' is not a key property.";
            throw new ArgumentException(message);
        }
        return ref _values[required.Index];
    }

    internal void WriteFactToBatch(nint batch) => WriteAllTo(batch, _kind.NativeId);

    internal void WritePartitionKeyToBatch(nint batch) => WriteAllTo(batch, NativeMethods.PartitionKeyKind);

    private void WriteAllTo(nint batch, uint kindId)
    {
        var code = NativeMethods.BatchAdd(batch, kindId, out var error);
        NativeCall.ThrowIfError(code, in error);
        for (var i = 0; i < _values.Length; i++)
        {
            _values[i].WriteToBatch(batch, _kind.Properties[i].NativeId);
        }
    }

    internal void WriteKeyToBatch(SchemaModel schema, nint batch)
    {
        schema.EnsureKindOwned(_kind);
        var code = NativeMethods.BatchAdd(batch, _kind.NativeId, out var error);
        NativeCall.ThrowIfError(code, in error);
        foreach (var keyIndex in _kind.KeyPropertyIndices)
        {
            _values[keyIndex].WriteToBatch(batch, _kind.Properties[keyIndex].NativeId);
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

    public void SetMissing(int propertyIndex) => SetSlot(propertyIndex, FactValue.Missing);

    public void SetValue<T>(int propertyIndex, T value)
    {
        var copy = PropertyCodec.ToFactValue(value);
        SetSlot(propertyIndex, copy);
    }

    public void SetAccessor<T>(int propertyIndex, Accessor<T> accessor) where T : notnull
    {
        var copy = accessor.ToFactValue();
        SetSlot(propertyIndex, copy);
    }

    internal void WriteToBatch(SchemaModel schema, nint batch)
    {
        var kind = Kind ?? schema.RequireKindByType(FactType);
        schema.EnsureKindOwned(kind);
        var keyIndices = kind.KeyPropertyIndices;
        if (_values.Count > keyIndices.Length)
        {
            var message = $"The key has {_values.Count} values, but fact kind '{kind.Name}' has {keyIndices.Length} key properties.";
            throw new ArgumentException(message);
        }

        var code = NativeMethods.BatchAdd(batch, kind.NativeId, out var error);
        NativeCall.ThrowIfError(code, in error);
        for (var i = 0; i < _values.Count; i++)
        {
            var propertyId = kind.Properties[keyIndices[i]].NativeId;
            _values[i].WriteToBatch(batch, propertyId);
        }
    }

    private void SetSlot(int index, FactValue value)
    {
        while (_values.Count <= index)
        {
            _values.Add(FactValue.Missing);
        }
        _values[index] = value;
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
        PropertyCodec.Write(SinkFor(propertyIndex), value);
    }

    public void SetAccessor<T>(int propertyIndex, Accessor<T> accessor) where T : notnull
    {
        accessor.WriteTo(SinkFor(propertyIndex));
    }

    private PropertySink SinkFor(int propertyIndex) =>
        PropertySink.ForBatch(_batch, _kind.Properties[propertyIndex].NativeId);
}

internal interface IRetractableKey
{
    void WriteToBatch(SchemaModel schema, nint batch);
}

/// <summary>A fact whose values are in a buffer.</summary>
internal interface IBufferedFact
{
    /// <summary>Fails if the fact is not initialized.</summary>
    FactRowBuffer RequireBuffer();
}

/// <summary>A fact being filled in by hand. Copies every value it is given.</summary>
[CodingRules.ConfigurationBuilder]
public readonly struct Fact : IBufferedFact
{
    internal readonly FactRowBuffer? Buffer;

    internal Fact(KindSchema kind)
    {
        Buffer = new FactRowBuffer(kind);
    }

    internal Fact(FactRowBuffer? buffer)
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

    FactRowBuffer IBufferedFact.RequireBuffer() => RequireBuffer();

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
        RequireBuffer()
            .Set(property.Property, value);
        return this;
    }

    /// <summary>Copies a required property value from an accessor.</summary>
    public Fact Set<T>(PropertyId<T> property, Accessor<T> value) where T : notnull
    {
        RequireBuffer()
            .SetFrom(property.Property, value);
        return this;
    }

    /// <summary>Sets an optional value-type property, or clears it when <c>null</c>.</summary>
    [OverloadResolutionPriority(1)]
    public Fact Set<T>(OptionalPropertyId<T> property, T? value) where T : struct
    {
        RequireBuffer()
            .SetOptional(property.Property, value);
        return this;
    }

    /// <summary>Sets an optional reference-type property, or clears it when <c>null</c>.</summary>
    [OverloadResolutionPriority(1)]
    public Fact Set<T>(OptionalPropertyId<T> property, T? value) where T : class
    {
        RequireBuffer()
            .SetOptional(property.Property, value);
        return this;
    }

    /// <summary>Copies an optional property from an accessor, or clears it when <c>null</c>.</summary>
    public Fact Set<T>(OptionalPropertyId<T> property, Accessor<T>? value) where T : notnull
    {
        RequireBuffer()
            .SetOptionalFrom(property.Property, value);
        return this;
    }

    /// <summary>Sets a required text property.</summary>
    public Fact Set(PropertyId<string> property, ReadOnlySpan<char> value)
    {
        RequireBuffer()
            .SetText(property.Property, value);
        return this;
    }

    /// <summary>Sets a required text property from UTF-8 bytes.</summary>
    public Fact Set(PropertyId<string> property, ReadOnlySpan<byte> utf8)
    {
        RequireBuffer()
            .SetBytes(property.Property, utf8);
        return this;
    }

    /// <summary>Sets a required bytes property.</summary>
    public Fact Set(PropertyId<byte[]> property, ReadOnlySpan<byte> value)
    {
        RequireBuffer()
            .SetBytes(property.Property, value);
        return this;
    }

    /// <summary>Sets an optional text property.</summary>
    public Fact Set(OptionalPropertyId<string> property, ReadOnlySpan<char> value)
    {
        RequireBuffer()
            .SetText(property.Property, value);
        return this;
    }

    /// <summary>Sets an optional text property from UTF-8 bytes.</summary>
    public Fact Set(OptionalPropertyId<string> property, ReadOnlySpan<byte> utf8)
    {
        RequireBuffer()
            .SetBytes(property.Property, utf8);
        return this;
    }

    /// <summary>Sets an optional bytes property.</summary>
    public Fact Set(OptionalPropertyId<byte[]> property, ReadOnlySpan<byte> value)
    {
        RequireBuffer()
            .SetBytes(property.Property, value);
        return this;
    }
}

/// <summary>A fact of <typeparamref name="TFact" /> with optional extra properties.</summary>
[CodingRules.ConfigurationBuilder]
public readonly struct Fact<TFact> : IBufferedFact where TFact : notnull
{
    internal readonly FactRowBuffer? Buffer;

    internal Fact(FactRowBuffer buffer)
    {
        Buffer = buffer;
    }

    FactRowBuffer IBufferedFact.RequireBuffer() => RequireBuffer();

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
        RequireBuffer()
            .Set(property.Property, value);
        return this;
    }

    /// <summary>Copies a required property value from an accessor.</summary>
    public Fact<TFact> Set<T>(PropertyId<TFact, T> property, Accessor<T> value) where T : notnull
    {
        RequireBuffer()
            .SetFrom(property.Property, value);
        return this;
    }

    /// <summary>Sets an optional value-type property, or clears it when <c>null</c>.</summary>
    [OverloadResolutionPriority(1)]
    public Fact<TFact> Set<T>(OptionalPropertyId<TFact, T> property, T? value) where T : struct
    {
        RequireBuffer()
            .SetOptional(property.Property, value);
        return this;
    }

    /// <summary>Sets an optional reference-type property, or clears it when <c>null</c>.</summary>
    [OverloadResolutionPriority(1)]
    public Fact<TFact> Set<T>(OptionalPropertyId<TFact, T> property, T? value) where T : class
    {
        RequireBuffer()
            .SetOptional(property.Property, value);
        return this;
    }

    /// <summary>Copies an optional property from an accessor, or clears it when <c>null</c>.</summary>
    public Fact<TFact> Set<T>(OptionalPropertyId<TFact, T> property, Accessor<T>? value) where T : notnull
    {
        RequireBuffer()
            .SetOptionalFrom(property.Property, value);
        return this;
    }

    /// <summary>Sets a required text property.</summary>
    public Fact<TFact> Set(PropertyId<TFact, string> property, ReadOnlySpan<char> value)
    {
        RequireBuffer()
            .SetText(property.Property, value);
        return this;
    }

    /// <summary>Sets a required text property from UTF-8 bytes.</summary>
    public Fact<TFact> Set(PropertyId<TFact, string> property, ReadOnlySpan<byte> utf8)
    {
        RequireBuffer()
            .SetBytes(property.Property, utf8);
        return this;
    }

    /// <summary>Sets a required bytes property.</summary>
    public Fact<TFact> Set(PropertyId<TFact, byte[]> property, ReadOnlySpan<byte> value)
    {
        RequireBuffer()
            .SetBytes(property.Property, value);
        return this;
    }

    /// <summary>Sets an optional text property.</summary>
    public Fact<TFact> Set(OptionalPropertyId<TFact, string> property, ReadOnlySpan<char> value)
    {
        RequireBuffer()
            .SetText(property.Property, value);
        return this;
    }

    /// <summary>Sets an optional text property from UTF-8 bytes.</summary>
    public Fact<TFact> Set(OptionalPropertyId<TFact, string> property, ReadOnlySpan<byte> utf8)
    {
        RequireBuffer()
            .SetBytes(property.Property, utf8);
        return this;
    }

    /// <summary>Sets an optional bytes property.</summary>
    public Fact<TFact> Set(OptionalPropertyId<TFact, byte[]> property, ReadOnlySpan<byte> value)
    {
        RequireBuffer()
            .SetBytes(property.Property, value);
        return this;
    }

    /// <summary>Converts to an untyped <see cref="Fact" />.</summary>
    public static implicit operator Fact(Fact<TFact> fact) => new(fact.Buffer);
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
        var shape = RequireShape();
        var kind = schema.RequireKindByType(typeof(TFact));
        var code = NativeMethods.BatchAdd(batch, kind.NativeId, out var error);
        NativeCall.ThrowIfError(code, in error);
        var target = new BatchRowTarget(batch, kind);
        shape.Write(Value, new ShapeWriter(target, kind.KeyPropertyIndices));
    }

    private KeyShape<TKey> RequireShape()
    {
        if (_shape is null)
        {
            var message = $"FactKey<{typeof(TFact).Name}, {typeof(TKey).Name}> is not initialized.";
            throw new ArgumentException(message);
        }
        return _shape;
    }

    private KeyData? Snapshot()
    {
        if (_shape is null)
        {
            return null;
        }
        return KeyData.Capture<TFact, TKey>(Value, _shape);
    }

    /// <summary>Snapshots the key into a <see cref="FactKey{TFact}" />.</summary>
    public static implicit operator FactKey<TFact>(FactKey<TFact, TKey> key) => new(key.Snapshot());

    /// <summary>Snapshots the key into an untyped <see cref="FactKey" />.</summary>
    public static implicit operator FactKey(FactKey<TFact, TKey> key) => new(key.Snapshot());
}

/// <summary>A snapshotted key identifying a fact of kind <typeparamref name="TFact" />.</summary>
public readonly struct FactKey<TFact> : IFactKey<TFact>, IRetractableKey where TFact : notnull
{
    private readonly KeyData? _data;

    internal FactKey(KeyData? data)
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
    public static implicit operator FactKey(FactKey<TFact> key) => new(key._data);
}

/// <summary>A snapshotted untyped fact key.</summary>
public readonly struct FactKey : IFactKey, IRetractableKey
{
    private readonly KeyData? _data;

    internal FactKey(KeyData? data)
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
    internal readonly FactRowBuffer Buffer;

    internal FactKeyBuilder(KindSchema schema)
    {
        Buffer = new FactRowBuffer(schema, keyOnly: true);
    }

    /// <summary>Sets a key property value.</summary>
    public FactKeyBuilder Set<T>(PropertyId<T> property, T value) where T : notnull
    {
        Buffer.Set(property.Property, value);
        return this;
    }

    /// <summary>Copies a key property value from an accessor.</summary>
    public FactKeyBuilder Set<T>(PropertyId<T> property, Accessor<T> value) where T : notnull
    {
        Buffer.SetFrom(property.Property, value);
        return this;
    }

    /// <summary>Sets a text key property value.</summary>
    public FactKeyBuilder Set(PropertyId<string> property, ReadOnlySpan<char> value)
    {
        Buffer.SetText(property.Property, value);
        return this;
    }

    /// <summary>Sets a text key property value from UTF-8 bytes.</summary>
    public FactKeyBuilder Set(PropertyId<string> property, ReadOnlySpan<byte> utf8)
    {
        Buffer.SetBytes(property.Property, utf8);
        return this;
    }

    /// <summary>Sets a bytes key property value.</summary>
    public FactKeyBuilder Set(PropertyId<byte[]> property, ReadOnlySpan<byte> value)
    {
        Buffer.SetBytes(property.Property, value);
        return this;
    }

    void IFactKey.Write()
    {
    }

    void IRetractableKey.WriteToBatch(SchemaModel schema, nint batch) => Buffer.WriteKeyToBatch(schema, batch);

    /// <summary>Snapshots the builder into an untyped <see cref="FactKey" />.</summary>
    public static implicit operator FactKey(FactKeyBuilder key) =>
        new(key.Buffer.SnapshotKey());
}

/// <summary>Builds a key for a fact kind bound to <typeparamref name="TFact" />.</summary>
public sealed class FactKeyBuilder<TFact> : IFactKey<TFact>, IRetractableKey where TFact : notnull
{
    internal readonly FactRowBuffer Buffer;

    internal FactKeyBuilder(KindSchema schema)
    {
        Buffer = new FactRowBuffer(schema, keyOnly: true);
    }

    /// <summary>Sets a key property value.</summary>
    public FactKeyBuilder<TFact> Set<T>(PropertyId<TFact, T> property, T value) where T : notnull
    {
        Buffer.Set(property.Property, value);
        return this;
    }

    /// <summary>Copies a key property value from an accessor.</summary>
    public FactKeyBuilder<TFact> Set<T>(PropertyId<TFact, T> property, Accessor<T> value) where T : notnull
    {
        Buffer.SetFrom(property.Property, value);
        return this;
    }

    /// <summary>Sets a text key property value.</summary>
    public FactKeyBuilder<TFact> Set(PropertyId<TFact, string> property, ReadOnlySpan<char> value)
    {
        Buffer.SetText(property.Property, value);
        return this;
    }

    /// <summary>Sets a text key property value from UTF-8 bytes.</summary>
    public FactKeyBuilder<TFact> Set(PropertyId<TFact, string> property, ReadOnlySpan<byte> utf8)
    {
        Buffer.SetBytes(property.Property, utf8);
        return this;
    }

    /// <summary>Sets a bytes key property value.</summary>
    public FactKeyBuilder<TFact> Set(PropertyId<TFact, byte[]> property, ReadOnlySpan<byte> value)
    {
        Buffer.SetBytes(property.Property, value);
        return this;
    }

    void IFactKey.Write()
    {
    }

    void IRetractableKey.WriteToBatch(SchemaModel schema, nint batch) => Buffer.WriteKeyToBatch(schema, batch);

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
