using System.ComponentModel;

namespace FactsLib.Generated;

// Used only by generated code.
[EditorBrowsable(EditorBrowsableState.Never)]
public abstract class FactShape<T> where T : notnull
{
    public static void Register(FactShape<T> shape) => throw null!;
    public abstract void Declare(ShapeBuilder properties);
    public abstract void Write(T value, ShapeWriter target);
    public abstract T Read(Accessor<T> source);
}

[EditorBrowsable(EditorBrowsableState.Never)]
public abstract class PartitionKeyShape<T> where T : notnull
{
    public static void Register(PartitionKeyShape<T> shape) => throw null!;
    public abstract void Declare(ShapeBuilder properties);
    public abstract void Write(T value, ShapeWriter target);
}

// Reads a record nested in a fact, such as a key record.
[EditorBrowsable(EditorBrowsableState.Never)]
public abstract class NestedShape<T> where T : notnull
{
    public static void Register(NestedShape<T> shape) => throw null!;
    public abstract T Read(Accessor<T> source);
}

[EditorBrowsable(EditorBrowsableState.Never)]
public abstract class KeyShape<TKey> where TKey : notnull
{
    public abstract void Write(TKey key, ShapeWriter target);
}

[EditorBrowsable(EditorBrowsableState.Never)]
public sealed class ShapeBuilder
{
    internal ShapeBuilder() { }
    public void Add<T>(string name, PropertyFlags flags) where T : notnull { }
    public void AddOptional<T>(string name) where T : notnull { }
}

[EditorBrowsable(EditorBrowsableState.Never)]
[CodingRules.ConfigurationBuilder]
public readonly ref struct ShapeWriter
{
    public void Set<T>(int position, T? value) { }
    public void SetAccessor<T>(int position, Accessor<T>? value) where T : notnull { }
}

[EditorBrowsable(EditorBrowsableState.Never)]
public static class Parts
{
    public static TValue GetValueAt<T, TValue>(Accessor<T> accessor, int position)
        where T : notnull where TValue : notnull => throw null!;
    public static TValue? GetOptionalValueAt<T, TValue>(Accessor<T> accessor, int position)
        where T : notnull where TValue : struct => throw null!;
    public static Accessor<TValue> GetAccessorAt<T, TValue>(Accessor<T> accessor, int position)
        where T : notnull where TValue : notnull => throw null!;
    public static Accessor<TValue>? GetOptionalAccessorAt<T, TValue>(Accessor<T> accessor, int position)
        where T : notnull where TValue : notnull => throw null!;
    public static void Record<TFact>(ChangeSet changes, TFact fact, string? note) where TFact : notnull { }
    public static void RecordMany<TFact>(ChangeSet changes, IEnumerable<TFact> facts, string? note)
        where TFact : notnull { }
    public static void Rescan<TFact>(ChangeSet changes, IEnumerable<TFact> facts, string? note)
        where TFact : notnull { }
    public static FactKey<TFact, TKey> NewKey<TFact, TKey>(TKey key, KeyShape<TKey> shape)
        where TFact : notnull where TKey : notnull => throw null!;
}
