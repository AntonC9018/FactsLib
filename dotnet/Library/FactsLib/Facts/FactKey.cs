using FactsLib.Generated;
using FactsLib.Native;

namespace FactsLib;

/// <summary>A fact key. Only the library can implement this interface.</summary>
public interface IFactKey
{
    internal void WriteToBatch(SchemaModel schema, nint batch);

    /// <summary>Copies the values, so that later changes do not matter.</summary>
    internal FactKey Copy();
}

/// <summary>A key identifying a fact of kind <typeparamref name="TFact" />.</summary>
public interface IFactKey<TFact> : IFactKey where TFact : notnull;

/// <summary>A strongly typed fact key holding its key value.</summary>
public readonly struct FactKey<TFact, TKey> : IFactKey<TFact>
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

    void IFactKey.WriteToBatch(SchemaModel schema, nint batch)
    {
        var shape = RequireShape();
        var kind = schema.RequireKindByType(typeof(TFact));
        var code = NativeMethods.BatchAdd(batch, kind.NativeId, out var error);
        NativeCall.ThrowIfError(code, in error);
        var target = new BatchRowTarget(batch, kind);
        shape.Write(Value, new ShapeWriter(target, kind.KeyPropertyIndices));
    }

    FactKey IFactKey.Copy()
    {
        var shape = RequireShape();
        var data = KeyData.Capture<TFact, TKey>(Value, shape);
        return new FactKey(data);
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
public readonly struct FactKey<TFact> : IFactKey<TFact> where TFact : notnull
{
    private readonly KeyData? _data;

    internal FactKey(KeyData? data)
    {
        _data = data;
    }

    void IFactKey.WriteToBatch(SchemaModel schema, nint batch)
    {
        var data = RequireData();
        data.WriteToBatch(schema, batch);
    }

    FactKey IFactKey.Copy() => new(RequireData());

    private KeyData RequireData()
    {
        if (_data is null)
        {
            var message = $"FactKey<{typeof(TFact).Name}> is not initialized.";
            throw new ArgumentException(message);
        }
        return _data;
    }

    /// <summary>Converts to an untyped <see cref="FactKey" />.</summary>
    public static implicit operator FactKey(FactKey<TFact> key) => new(key._data);
}

/// <summary>A snapshotted untyped fact key.</summary>
public readonly struct FactKey : IFactKey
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

    void IFactKey.WriteToBatch(SchemaModel schema, nint batch)
    {
        var data = RequireData();
        data.WriteToBatch(schema, batch);
    }

    FactKey IFactKey.Copy() => new(RequireData());

    private KeyData RequireData() => _data ?? throw new ArgumentException("FactKey is not initialized.");
}
