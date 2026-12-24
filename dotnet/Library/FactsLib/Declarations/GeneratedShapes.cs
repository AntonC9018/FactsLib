using System.ComponentModel;
using FactsLib.Native;

namespace FactsLib.Generated;

/// <summary>Used only by generated code.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public abstract class FactShape<T> where T : notnull
{
    internal static FactShape<T>? Registered { get; private set; }

    /// <summary>Registers the generated shape for <typeparamref name="T" />.</summary>
    public static void Register(FactShape<T> shape)
    {
        ArgumentNullException.ThrowIfNull(shape);
        Registered = shape;
    }

    /// <summary>Declares the fact kind's properties.</summary>
    public abstract void Declare(ShapeBuilder properties);

    /// <summary>Writes the fact's property values to <paramref name="target" />.</summary>
    public abstract void Write(T value, ShapeWriter target);

    /// <summary>Reads a <typeparamref name="T" /> copy from <paramref name="source" />.</summary>
    public abstract T Read(Accessor<T> source);
}

/// <summary>Used only by generated code.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public abstract class PartitionKeyShape<T> where T : notnull
{
    internal static PartitionKeyShape<T>? Registered { get; private set; }

    /// <summary>Registers the generated partition key shape for <typeparamref name="T" />.</summary>
    public static void Register(PartitionKeyShape<T> shape)
    {
        ArgumentNullException.ThrowIfNull(shape);
        Registered = shape;
    }

    /// <summary>Declares the partition key's properties.</summary>
    public abstract void Declare(ShapeBuilder properties);

    /// <summary>Writes the partition key's values to <paramref name="target" />.</summary>
    public abstract void Write(T value, ShapeWriter target);
}

/// <summary>Reads a record nested in a fact, such as a key record. Used only by generated code.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public abstract class NestedShape<T> where T : notnull
{
    internal static NestedShape<T>? Registered { get; private set; }

    /// <summary>Registers the generated nested shape for <typeparamref name="T" />.</summary>
    public static void Register(NestedShape<T> shape)
    {
        ArgumentNullException.ThrowIfNull(shape);
        Registered = shape;
    }

    /// <summary>Reads a <typeparamref name="T" /> copy from <paramref name="source" />.</summary>
    public abstract T Read(Accessor<T> source);
}

/// <summary>Used only by generated code.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public abstract class KeyShape<TKey> where TKey : notnull
{
    /// <summary>Writes the key's values to <paramref name="target" />.</summary>
    public abstract void Write(TKey key, ShapeWriter target);
}

/// <summary>Used only by generated code.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public sealed class ShapeBuilder
{
    private readonly List<DeclaredProperty> _properties = [];

    internal ShapeBuilder()
    {
    }

    internal IReadOnlyList<DeclaredProperty> Properties => _properties;

    /// <summary>Adds a required or key property.</summary>
    public void Add<T>(string name, PropertyFlags flags) where T : notnull
    {
        Declare<T>(name, flags.ToNative());
    }

    /// <summary>Adds an optional property.</summary>
    public void AddOptional<T>(string name) where T : notnull
    {
        Declare<T>(name, FactsPropertyFlags.Optional);
    }

    private void Declare<T>(string name, FactsPropertyFlags flags)
    {
        var property = new DeclaredProperty(
            Name: name,
            ClrType: typeof(T),
            Codec: PropertyCodec<T>.Required,
            Flags: flags);
        _properties.Add(property);
    }
}

/// <summary>Used only by generated code.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
[CodingRules.ConfigurationBuilder]
public readonly ref struct ShapeWriter
{
    private readonly IShapeTarget _target;
    private readonly int[]? _positionMap;

    internal ShapeWriter(IShapeTarget target, int[]? positionMap = null)
    {
        _target = target;
        _positionMap = positionMap;
    }

    /// <summary>Writes a property value at <paramref name="position" />.</summary>
    public void Set<T>(int position, T? value)
    {
        var mapped = MapPosition(position);
        if (value is null)
        {
            _target.SetMissing(mapped);
            return;
        }
        _target.SetValue(mapped, value);
    }

    /// <summary>Writes an accessor's value at <paramref name="position" />.</summary>
    public void SetAccessor<T>(int position, Accessor<T>? value) where T : notnull
    {
        var mapped = MapPosition(position);
        if (value is null)
        {
            _target.SetMissing(mapped);
            return;
        }
        _target.SetAccessor(mapped, value.Value);
    }

    private int MapPosition(int position) =>
        _positionMap is null ? position : _positionMap[position];
}

/// <summary>Used only by generated code.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public static class Parts
{
    /// <summary>Reads a required non-in-place value at <paramref name="position" />.</summary>
    public static TValue GetValueAt<T, TValue>(Accessor<T> accessor, int position)
        where T : notnull where TValue : notnull =>
        accessor.ReadValueAt<TValue>(position);

    /// <summary>Reads an optional non-in-place value at <paramref name="position" />.</summary>
    public static TValue? GetOptionalValueAt<T, TValue>(Accessor<T> accessor, int position)
        where T : notnull where TValue : struct =>
        accessor.ReadOptionalStructAt<TValue>(position);

    /// <summary>Reads a required in-place accessor at <paramref name="position" />.</summary>
    public static Accessor<TValue> GetAccessorAt<T, TValue>(Accessor<T> accessor, int position)
        where T : notnull where TValue : notnull =>
        accessor.ReadAccessorAt<TValue>(position);

    /// <summary>Reads an optional in-place accessor at <paramref name="position" />.</summary>
    public static Accessor<TValue>? GetOptionalAccessorAt<T, TValue>(Accessor<T> accessor, int position)
        where T : notnull where TValue : notnull =>
        accessor.ReadOptionalAccessorAt<TValue>(position);

    /// <summary>Reads an input of a job in place.</summary>
    public static Accessor<TFact> GetInput<TInputs, TFact>(Inputs<TInputs> inputs, string name)
        where TInputs : notnull where TFact : notnull =>
        inputs.Get<TFact>(name);

    /// <summary>Reads an input of a job in place, or returns <c>null</c> if the lookup found nothing.</summary>
    public static Accessor<TFact>? FindInput<TInputs, TFact>(Inputs<TInputs> inputs, string name)
        where TInputs : notnull where TFact : notnull =>
        inputs.Find<TFact>(name);

    /// <summary>Reads the facts of a set lookup of a job in place.</summary>
    public static FactCollection<TFact> GetInputSet<TInputs, TFact>(Inputs<TInputs> inputs, string name)
        where TInputs : notnull where TFact : notnull =>
        inputs.GetSet<TFact>(name);

    /// <summary>Creates a typed fact key.</summary>
    public static FactKey<TFact, TKey> NewKey<TFact, TKey>(TKey key, KeyShape<TKey> shape)
        where TFact : notnull where TKey : notnull
    {
        ArgumentNullException.ThrowIfNull(key);
        ArgumentNullException.ThrowIfNull(shape);
        return new FactKey<TFact, TKey>(key, shape);
    }
}

internal sealed record DeclaredProperty(
    string Name,
    Type ClrType,
    PropertyCodec Codec,
    FactsPropertyFlags Flags);

internal interface IShapeTarget
{
    void SetMissing(int propertyIndex);
    void SetValue<T>(int propertyIndex, T value);
    void SetAccessor<T>(int propertyIndex, Accessor<T> accessor) where T : notnull;
}
