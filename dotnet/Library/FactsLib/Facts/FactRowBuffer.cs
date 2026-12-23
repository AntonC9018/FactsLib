using FactsLib.Generated;
using FactsLib.Native;

namespace FactsLib;

/// <summary>A fact whose values are in a buffer.</summary>
internal interface IBufferedFact
{
    /// <summary>Fails if the fact is not initialized.</summary>
    FactRowBuffer RequireBuffer();
}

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

    private void WriteAllTo(nint batch, NativeKindId kindId)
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

    internal FactRowBuffer Clone()
    {
        var copy = new FactRowBuffer(_kind, _keyOnly);
        Array.Copy(sourceArray: _values, destinationArray: copy._values, length: _values.Length);
        return copy;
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
