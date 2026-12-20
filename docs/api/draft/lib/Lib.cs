using System.ComponentModel;
using System.Linq.Expressions;
using System.Runtime.CompilerServices;

namespace FactsLib;

[AttributeUsage(AttributeTargets.Class | AttributeTargets.Struct, Inherited = false)]
public sealed class FactKindAttribute : Attribute;

[AttributeUsage(AttributeTargets.Property | AttributeTargets.Parameter)]
public sealed class FactKeyAttribute : Attribute;

[Flags]
public enum PropertyFlags { None = 0, Key = 1 }

public sealed class FactsBuilder
{
    public FactKind<TFact> Kind<TFact>() where TFact : notnull => throw null!;
    public FactKind<TFact> AddKind<TFact>(string name) where TFact : notnull => throw null!;
    public FactKind AddKind(string name) => throw null!;
    public PartitionKey<TKey> PartitionKey<TKey>() where TKey : notnull => throw null!;
    public PartitionKey AddPartitionKey() => throw null!;
    public InputFolder InputFolder(string name) => throw null!;
    public Task<FactsEngine> Open(string connectionString, CancellationToken ct) => throw null!;
}

public sealed class InputFolder
{
    internal InputFolder() { }
    public string Name => throw null!;
}

// Property types: int, long, bool, enums, DateTimeOffset, DateOnly, Guid, string, byte[],
// FileContent, Hash<T>, Fingerprint<T>. Any other T throws when it is declared.
public readonly record struct FactKind
{
    public string Name => throw null!;
    public PropertyId<T> AddProperty<T>(string name, PropertyFlags flags = PropertyFlags.None)
        where T : notnull => throw null!;
    public OptionalPropertyId<T> AddOptionalProperty<T>(string name) where T : notnull => throw null!;
    public Fact NewFact() => throw null!;
    public FactKeyBuilder NewKey() => throw null!;
}

public readonly record struct FactKind<TFact> where TFact : notnull
{
    public string Name => throw null!;
    public PropertyId<TFact, T> AddProperty<T>(string name, PropertyFlags flags = PropertyFlags.None)
        where T : notnull => throw null!;
    public OptionalPropertyId<TFact, T> AddOptionalProperty<T>(string name) where T : notnull => throw null!;
    public Fact<TFact> NewFact(TFact value) => throw null!;
    public FactKeyBuilder<TFact> NewKey() => throw null!;
    public static implicit operator FactKind(FactKind<TFact> kind) => throw null!;
}

public readonly record struct PropertyId
{
    public string Name => throw null!;
}

public readonly record struct PropertyId<T> where T : notnull
{
    public string Name => throw null!;
    public static implicit operator PropertyId(PropertyId<T> property) => throw null!;
}

public readonly record struct OptionalPropertyId<T> where T : notnull
{
    public string Name => throw null!;
    public Filter IsMissing() => throw null!;
    public static implicit operator PropertyId(OptionalPropertyId<T> property) => throw null!;
}

public readonly record struct PropertyId<TFact, T> where TFact : notnull where T : notnull
{
    public string Name => throw null!;
    public static implicit operator PropertyId<T>(PropertyId<TFact, T> property) => throw null!;
    public static implicit operator PropertyId(PropertyId<TFact, T> property) => throw null!;
}

public readonly record struct OptionalPropertyId<TFact, T> where TFact : notnull where T : notnull
{
    public string Name => throw null!;
    public Filter<TFact> IsMissing() => throw null!;
    public static implicit operator OptionalPropertyId<T>(OptionalPropertyId<TFact, T> property) => throw null!;
    public static implicit operator PropertyId(OptionalPropertyId<TFact, T> property) => throw null!;
}

// Filters by id, for kinds without a class.
public readonly struct Filter
{
    public static Filter operator &(Filter left, Filter right) => throw null!;
    public static Filter operator |(Filter left, Filter right) => throw null!;
}

// Built from the ids of properties added to a kind with a class, such as one it does not have.
public readonly struct Filter<TFact> where TFact : notnull
{
    public static Filter<TFact> operator &(Filter<TFact> left, Filter<TFact> right) => throw null!;
    public static Filter<TFact> operator |(Filter<TFact> left, Filter<TFact> right) => throw null!;
}

[EditorBrowsable(EditorBrowsableState.Never)]
public static class Filters
{
    extension<T>(PropertyId<T> property) where T : notnull
    {
        public Filter EqualTo(T value) => throw null!;
        public Filter EqualTo(Accessor<T> value) => throw null!;
    }

    extension<T>(OptionalPropertyId<T> property) where T : notnull
    {
        public Filter EqualTo(T value) => throw null!;
        public Filter EqualTo(Accessor<T> value) => throw null!;
    }

    extension(PropertyId<string> property)
    {
        public Filter EqualTo(ReadOnlySpan<char> value) => throw null!;
        public Filter EqualTo(ReadOnlySpan<byte> utf8) => throw null!;
    }

    extension(OptionalPropertyId<string> property)
    {
        public Filter EqualTo(ReadOnlySpan<char> value) => throw null!;
        public Filter EqualTo(ReadOnlySpan<byte> utf8) => throw null!;
    }

    extension(PropertyId<byte[]> property)
    {
        public Filter EqualTo(ReadOnlySpan<byte> value) => throw null!;
    }

    extension(OptionalPropertyId<byte[]> property)
    {
        public Filter EqualTo(ReadOnlySpan<byte> value) => throw null!;
    }

    extension<TFact, T>(PropertyId<TFact, T> property) where TFact : notnull where T : notnull
    {
        public Filter<TFact> EqualTo(T value) => throw null!;
        public Filter<TFact> EqualTo(Accessor<T> value) => throw null!;
    }

    extension<TFact, T>(OptionalPropertyId<TFact, T> property) where TFact : notnull where T : notnull
    {
        public Filter<TFact> EqualTo(T value) => throw null!;
        public Filter<TFact> EqualTo(Accessor<T> value) => throw null!;
    }

    extension<TFact>(PropertyId<TFact, string> property) where TFact : notnull
    {
        public Filter<TFact> EqualTo(ReadOnlySpan<char> value) => throw null!;
        public Filter<TFact> EqualTo(ReadOnlySpan<byte> utf8) => throw null!;
    }

    extension<TFact>(OptionalPropertyId<TFact, string> property) where TFact : notnull
    {
        public Filter<TFact> EqualTo(ReadOnlySpan<char> value) => throw null!;
        public Filter<TFact> EqualTo(ReadOnlySpan<byte> utf8) => throw null!;
    }

    extension<TFact>(PropertyId<TFact, byte[]> property) where TFact : notnull
    {
        public Filter<TFact> EqualTo(ReadOnlySpan<byte> value) => throw null!;
    }

    extension<TFact>(OptionalPropertyId<TFact, byte[]> property) where TFact : notnull
    {
        public Filter<TFact> EqualTo(ReadOnlySpan<byte> value) => throw null!;
    }

    // Files are compared by their hash.
    extension<TFact>(PropertyId<TFact, FileContent> property) where TFact : notnull
    {
        public Filter<TFact> EqualTo(Hash<byte[]> hash) => throw null!;
        [Obsolete("Compare files by hash: EqualTo(file.Hash).", error: true)]
        public Filter<TFact> EqualTo(FileContent file) => throw null!;
        [Obsolete("Compare files by hash: EqualTo(file.Hash).", error: true)]
        public Filter<TFact> EqualTo(Accessor<FileContent> file) => throw null!;
    }

    extension<TFact>(OptionalPropertyId<TFact, FileContent> property) where TFact : notnull
    {
        public Filter<TFact> EqualTo(Hash<byte[]> hash) => throw null!;
        [Obsolete("Compare files by hash: EqualTo(file.Hash).", error: true)]
        public Filter<TFact> EqualTo(FileContent file) => throw null!;
        [Obsolete("Compare files by hash: EqualTo(file.Hash).", error: true)]
        public Filter<TFact> EqualTo(Accessor<FileContent> file) => throw null!;
    }

    // Files are compared by their hash.
    extension(PropertyId<FileContent> property)
    {
        public Filter EqualTo(Hash<byte[]> hash) => throw null!;
        [Obsolete("Compare files by hash: EqualTo(file.Hash).", error: true)]
        public Filter EqualTo(FileContent file) => throw null!;
        [Obsolete("Compare files by hash: EqualTo(file.Hash).", error: true)]
        public Filter EqualTo(Accessor<FileContent> file) => throw null!;
    }

    extension(OptionalPropertyId<FileContent> property)
    {
        public Filter EqualTo(Hash<byte[]> hash) => throw null!;
        [Obsolete("Compare files by hash: EqualTo(file.Hash).", error: true)]
        public Filter EqualTo(FileContent file) => throw null!;
        [Obsolete("Compare files by hash: EqualTo(file.Hash).", error: true)]
        public Filter EqualTo(Accessor<FileContent> file) => throw null!;
    }
}

// A fact being filled in by hand. Copies every value it is given.
[CodingRules.ConfigurationBuilder]
public readonly struct Fact
{
    public FactKind Kind => throw null!;
    public Fact Set<T>(PropertyId<T> property, T value) where T : notnull => throw null!;
    public Fact Set<T>(PropertyId<T> property, Accessor<T> value) where T : notnull => throw null!;
    [OverloadResolutionPriority(1)]
    public Fact Set<T>(OptionalPropertyId<T> property, T? value) where T : struct => throw null!;
    [OverloadResolutionPriority(1)]
    public Fact Set<T>(OptionalPropertyId<T> property, T? value) where T : class => throw null!;
    public Fact Set<T>(OptionalPropertyId<T> property, Accessor<T>? value) where T : notnull => throw null!;
    public Fact Set(PropertyId<string> property, ReadOnlySpan<char> value) => throw null!;
    public Fact Set(PropertyId<string> property, ReadOnlySpan<byte> utf8) => throw null!;
    public Fact Set(PropertyId<byte[]> property, ReadOnlySpan<byte> value) => throw null!;
    public Fact Set(OptionalPropertyId<string> property, ReadOnlySpan<char> value) => throw null!;
    public Fact Set(OptionalPropertyId<string> property, ReadOnlySpan<byte> utf8) => throw null!;
    public Fact Set(OptionalPropertyId<byte[]> property, ReadOnlySpan<byte> value) => throw null!;
}

[CodingRules.ConfigurationBuilder]
public readonly struct Fact<TFact> where TFact : notnull
{
    public Fact<TFact> Set<T>(PropertyId<TFact, T> property, T value) where T : notnull => throw null!;
    public Fact<TFact> Set<T>(PropertyId<TFact, T> property, Accessor<T> value) where T : notnull => throw null!;
    [OverloadResolutionPriority(1)]
    public Fact<TFact> Set<T>(OptionalPropertyId<TFact, T> property, T? value) where T : struct => throw null!;
    [OverloadResolutionPriority(1)]
    public Fact<TFact> Set<T>(OptionalPropertyId<TFact, T> property, T? value) where T : class => throw null!;
    public Fact<TFact> Set<T>(OptionalPropertyId<TFact, T> property, Accessor<T>? value) where T : notnull
        => throw null!;
    public Fact<TFact> Set(PropertyId<TFact, string> property, ReadOnlySpan<char> value) => throw null!;
    public Fact<TFact> Set(PropertyId<TFact, string> property, ReadOnlySpan<byte> utf8) => throw null!;
    public Fact<TFact> Set(PropertyId<TFact, byte[]> property, ReadOnlySpan<byte> value) => throw null!;
    public Fact<TFact> Set(OptionalPropertyId<TFact, string> property, ReadOnlySpan<char> value) => throw null!;
    public Fact<TFact> Set(OptionalPropertyId<TFact, string> property, ReadOnlySpan<byte> utf8) => throw null!;
    public Fact<TFact> Set(OptionalPropertyId<TFact, byte[]> property, ReadOnlySpan<byte> value) => throw null!;
    public static implicit operator Fact(Fact<TFact> fact) => throw null!;
}

// Only the library can implement these.
public interface IFactKey
{
    internal void Write();
}

public interface IFactKey<TFact> : IFactKey where TFact : notnull;

public readonly struct FactKey<TFact, TKey> : IFactKey<TFact> where TFact : notnull where TKey : notnull
{
    public TKey Value => throw null!;
    void IFactKey.Write() => throw null!;
    public static implicit operator FactKey<TFact>(FactKey<TFact, TKey> key) => throw null!;
    public static implicit operator FactKey(FactKey<TFact, TKey> key) => throw null!;
}

public readonly struct FactKey<TFact> : IFactKey<TFact> where TFact : notnull
{
    void IFactKey.Write() => throw null!;
    public static implicit operator FactKey(FactKey<TFact> key) => throw null!;
}

public readonly struct FactKey : IFactKey
{
    public FactKind Kind => throw null!;
    void IFactKey.Write() => throw null!;
}

// Key properties are never optional, so only the required ids are accepted.
public sealed class FactKeyBuilder : IFactKey
{
    internal FactKeyBuilder() { }
    public FactKeyBuilder Set<T>(PropertyId<T> property, T value) where T : notnull => throw null!;
    public FactKeyBuilder Set<T>(PropertyId<T> property, Accessor<T> value) where T : notnull => throw null!;
    public FactKeyBuilder Set(PropertyId<string> property, ReadOnlySpan<char> value) => throw null!;
    public FactKeyBuilder Set(PropertyId<string> property, ReadOnlySpan<byte> utf8) => throw null!;
    public FactKeyBuilder Set(PropertyId<byte[]> property, ReadOnlySpan<byte> value) => throw null!;
    void IFactKey.Write() => throw null!;
    public static implicit operator FactKey(FactKeyBuilder key) => throw null!;
}

public sealed class FactKeyBuilder<TFact> : IFactKey<TFact> where TFact : notnull
{
    internal FactKeyBuilder() { }
    public FactKeyBuilder<TFact> Set<T>(PropertyId<TFact, T> property, T value) where T : notnull => throw null!;
    public FactKeyBuilder<TFact> Set<T>(PropertyId<TFact, T> property, Accessor<T> value) where T : notnull
        => throw null!;
    public FactKeyBuilder<TFact> Set(PropertyId<TFact, string> property, ReadOnlySpan<char> value) => throw null!;
    public FactKeyBuilder<TFact> Set(PropertyId<TFact, string> property, ReadOnlySpan<byte> utf8) => throw null!;
    public FactKeyBuilder<TFact> Set(PropertyId<TFact, byte[]> property, ReadOnlySpan<byte> value) => throw null!;
    void IFactKey.Write() => throw null!;
    public static implicit operator FactKey<TFact>(FactKeyBuilder<TFact> key) => throw null!;
    public static implicit operator FactKey(FactKeyBuilder<TFact> key) => throw null!;
}

public readonly struct PartitionKey<TKey> where TKey : notnull;

public readonly struct PartitionKey
{
    public PropertyId<T> AddProperty<T>(string name) where T : notnull => throw null!;
    public PartitionKeyBuilder NewKey() => throw null!;
}

public sealed class PartitionKeyBuilder
{
    internal PartitionKeyBuilder() { }
    public PartitionKeyBuilder Set<T>(PropertyId<T> property, T value) where T : notnull => throw null!;
    public PartitionKeyBuilder Set<T>(PropertyId<T> property, Accessor<T> value) where T : notnull => throw null!;
    public PartitionKeyBuilder Set(PropertyId<string> property, ReadOnlySpan<char> value) => throw null!;
    public PartitionKeyBuilder Set(PropertyId<string> property, ReadOnlySpan<byte> utf8) => throw null!;
    public PartitionKeyBuilder Set(PropertyId<byte[]> property, ReadOnlySpan<byte> value) => throw null!;
}

// For the lambdas of QueryCurrent: reads a property the class does not have.
public static class Facts
{
    public static T GetValue<TFact, T>(TFact fact, PropertyId<TFact, T> property)
        where TFact : notnull where T : notnull => throw null!;
}

[EditorBrowsable(EditorBrowsableState.Never)]
public static class OptionalStructFacts
{
    extension(Facts)
    {
        public static T? GetValue<TFact, T>(TFact fact, OptionalPropertyId<TFact, T> property)
            where TFact : notnull where T : struct => throw null!;
    }
}

[EditorBrowsable(EditorBrowsableState.Never)]
public static class OptionalClassFacts
{
    extension(Facts)
    {
        public static T? GetValue<TFact, T>(TFact fact, OptionalPropertyId<TFact, T> property)
            where TFact : notnull where T : class => throw null!;
    }
}

// Reads a fact or a value in place, valid until the query moves to its next chunk.
// GetValue() copies, and the copy never refers to the engine's memory. Formatting a record or
// a file builds the copy first.
public readonly struct Accessor<T> : IEquatable<Accessor<T>>, ISpanFormattable, IUtf8SpanFormattable
    where T : notnull
{
    public T GetValue() => throw null!;
    public TValue GetValue<TValue>(PropertyId<T, TValue> property) where TValue : notnull => throw null!;
    public Accessor<TValue> GetAccessor<TValue>(PropertyId<T, TValue> property) where TValue : notnull
        => throw null!;
    public Accessor<TValue>? GetAccessor<TValue>(OptionalPropertyId<T, TValue> property) where TValue : notnull
        => throw null!;
    public override string ToString() => throw null!;
    public bool Equals(Accessor<T> other) => throw null!;
    public override bool Equals(object? obj) => throw null!;
    public override int GetHashCode() => throw null!;
    public static bool operator ==(Accessor<T> left, Accessor<T> right) => throw null!;
    public static bool operator !=(Accessor<T> left, Accessor<T> right) => throw null!;
    string IFormattable.ToString(string? format, IFormatProvider? provider) => throw null!;
    bool ISpanFormattable.TryFormat(Span<char> d, out int w, ReadOnlySpan<char> f, IFormatProvider? p)
        => throw null!;
    bool IUtf8SpanFormattable.TryFormat(Span<byte> d, out int w, ReadOnlySpan<char> f, IFormatProvider? p)
        => throw null!;
}

// A fact of a kind without a class.
public readonly struct Accessor : IEquatable<Accessor>
{
    public FactKind Kind => throw null!;
    public T GetValue<T>(PropertyId<T> property) where T : notnull => throw null!;
    public Accessor<T> GetAccessor<T>(PropertyId<T> property) where T : notnull => throw null!;
    public Accessor<T>? GetAccessor<T>(OptionalPropertyId<T> property) where T : notnull => throw null!;
    public override string ToString() => throw null!;
    public bool Equals(Accessor other) => throw null!;
    public override bool Equals(object? obj) => throw null!;
    public override int GetHashCode() => throw null!;
    public static bool operator ==(Accessor left, Accessor right) => throw null!;
    public static bool operator !=(Accessor left, Accessor right) => throw null!;
}

// GetValue for optional properties: T? means Nullable<T> for structs, so they need two methods.
[EditorBrowsable(EditorBrowsableState.Never)]
public static class OptionalStructValues
{
    extension(Accessor accessor)
    {
        public T? GetValue<T>(OptionalPropertyId<T> property) where T : struct => throw null!;
    }

    extension<TFact>(Accessor<TFact> accessor) where TFact : notnull
    {
        public T? GetValue<T>(OptionalPropertyId<TFact, T> property) where T : struct => throw null!;
    }
}

[EditorBrowsable(EditorBrowsableState.Never)]
public static class OptionalClassValues
{
    extension(Accessor accessor)
    {
        public T? GetValue<T>(OptionalPropertyId<T> property) where T : class => throw null!;
    }

    extension<TFact>(Accessor<TFact> accessor) where TFact : notnull
    {
        public T? GetValue<T>(OptionalPropertyId<TFact, T> property) where T : class => throw null!;
    }
}

[EditorBrowsable(EditorBrowsableState.Never)]
public static class TextAccessors
{
    extension(Accessor<string> text)
    {
        public ReadOnlySpan<byte> Utf8 => throw null!;
    }
}

[EditorBrowsable(EditorBrowsableState.Never)]
public static class BytesAccessors
{
    extension(Accessor<byte[]> bytes)
    {
        public ReadOnlySpan<byte> Span => throw null!;
    }
}

[EditorBrowsable(EditorBrowsableState.Never)]
public static class FileAccessors
{
    extension(Accessor<FileContent> file)
    {
        public InputFolder? Folder => throw null!;
        public Accessor<string> Path => throw null!;
        public long Size => throw null!;
        public DateTimeOffset ModifiedAt => throw null!;
        public Hash<byte[]> Hash => throw null!;
    }
}

public readonly struct Hash<T> : IEquatable<Hash<T>>
{
    public override string ToString() => throw null!;
    public bool Equals(Hash<T> other) => throw null!;
    public override bool Equals(object? obj) => throw null!;
    public override int GetHashCode() => throw null!;
    public static bool operator ==(Hash<T> left, Hash<T> right) => throw null!;
    public static bool operator !=(Hash<T> left, Hash<T> right) => throw null!;
}

public static class Hash
{
    public static Hash<string> Of(string text) => throw null!;
    public static Hash<string> Of(Accessor<string> text) => throw null!;
    public static Hash<byte[]> Of(byte[] bytes) => throw null!;
    public static Hash<byte[]> Of(ReadOnlySpan<byte> bytes) => throw null!;
    public static Hash<byte[]> Of(Accessor<byte[]> bytes) => throw null!;
    public static Task<Hash<byte[]>> Of(Stream bytes, CancellationToken ct) => throw null!;
}

public static class Fingerprint
{
    public static Fingerprint<string> Of(string text) => throw null!;
    public static Fingerprint<string> Of(Accessor<string> text) => throw null!;
    public static Fingerprint<byte[]> Of(byte[] bytes) => throw null!;
    public static Fingerprint<byte[]> Of(ReadOnlySpan<byte> bytes) => throw null!;
    public static Fingerprint<byte[]> Of(Accessor<byte[]> bytes) => throw null!;
    public static Task<Fingerprint<byte[]>> Of(Stream bytes, CancellationToken ct) => throw null!;
}

public readonly struct Fingerprint<T> : IEquatable<Fingerprint<T>>
{
    public override string ToString() => throw null!;
    public bool Equals(Fingerprint<T> other) => throw null!;
    public override bool Equals(object? obj) => throw null!;
    public override int GetHashCode() => throw null!;
    public static bool operator ==(Fingerprint<T> left, Fingerprint<T> right) => throw null!;
    public static bool operator !=(Fingerprint<T> left, Fingerprint<T> right) => throw null!;
}

public sealed record FileContent
{
    internal FileContent() { }
    public InputFolder? Folder => throw null!;
    public string Path => throw null!;
    public long Size => throw null!;
    public DateTimeOffset ModifiedAt => throw null!;
    public Hash<byte[]> Hash => throw null!;
}

public sealed class FactsEngine : IAsyncDisposable
{
    internal FactsEngine() { }
    public bool NeedsMigration => throw null!;
    public Task Migrate(CancellationToken ct) => throw null!;
    public Task<Partition> OpenPartition<TKey>(
        PartitionKey<TKey> declared, TKey key, PartitionOptions options, CancellationToken ct)
        where TKey : notnull => throw null!;
    public Task<Partition> OpenPartition(PartitionKeyBuilder key, PartitionOptions options, CancellationToken ct)
        => throw null!;
    public ValueTask DisposeAsync() => throw null!;
}

public enum PartitionMode { Open = 0, Create = 1, OpenOrCreate = 2 }

public sealed class PartitionOptions
{
    public PartitionMode Mode { get; init; } = PartitionMode.Open;
    public Dictionary<InputFolder, string> InputFolders { get; } = new();
}

public sealed class Partition : IAsyncDisposable
{
    internal Partition() { }
    public ChangeSet NewChangeSet() => throw null!;
    public Task<FileContent> InputFile(InputFolder folder, string path, CancellationToken ct) => throw null!;
    public IAsyncEnumerable<Accessor<TFact>> QueryAllCurrent<TFact>(CancellationToken ct) where TFact : notnull
        => throw null!;

    // A filter is either a lambda or built from property ids; both are wanted.
#pragma warning disable CR1001
    public IAsyncEnumerable<Accessor<TFact>> QueryCurrent<TFact>(Filter<TFact> filter, CancellationToken ct)
        where TFact : notnull => throw null!;
    public IAsyncEnumerable<Accessor<TFact>> QueryCurrent<TFact>(
        Expression<Func<TFact, bool>> filter, CancellationToken ct) where TFact : notnull => throw null!;
#pragma warning restore CR1001
    public IAsyncEnumerable<Accessor> QueryAllCurrent(FactKind kind, CancellationToken ct) => throw null!;
    public IAsyncEnumerable<Accessor> QueryCurrent(FactKind kind, Filter filter, CancellationToken ct)
        => throw null!;
    public ValueTask DisposeAsync() => throw null!;
}

public readonly record struct ChangeCounts(int Added, int Changed, int Retracted, int Unchanged);

// Collects changes; Save writes them in one transaction.
// Each overload takes the same thing in a different form, so CR1001 does not apply.
#pragma warning disable CR1001
public sealed class ChangeSet : IDisposable
{
    internal ChangeSet() { }
    // The generator's analyzer refuses what is never a fact, judging by the argument's own type:
    // a string, a number, a collection, an accessor, Fact or a key, with a message that says what
    // to pass instead, such as RecordRange for a collection. A kind declared by AddKind<TFact>
    // without [FactKind], or a TFact that is the caller's type parameter, is checked when Record
    // is called: a type that is not a declared kind throws.
    public void Record<TFact>(TFact fact, string? note = null) where TFact : notnull { }
    public void Record<TFact>(Fact<TFact> fact, string? note = null) where TFact : notnull { }
    public void Record(Fact fact, string? note = null) { }
    public void RecordRange<TFact>(IEnumerable<TFact> facts, string? note = null) where TFact : notnull { }
    public void RecordRange<TFact>(IEnumerable<Fact<TFact>> facts, string? note = null) where TFact : notnull { }
    public void RecordRange(IEnumerable<Fact> facts, string? note = null) { }
    public void RecordRange<TFact>(ReadOnlySpan<TFact> facts, string? note = null) where TFact : notnull { }
    public void RecordRange<TFact>(ReadOnlySpan<Fact<TFact>> facts, string? note = null) where TFact : notnull { }
    public void RecordRange(ReadOnlySpan<Fact> facts, string? note = null) { }
    public void Rescan<TFact>(IEnumerable<TFact> facts, string? note = null) where TFact : notnull { }
    public void Rescan<TFact>(IEnumerable<Fact<TFact>> facts, string? note = null) where TFact : notnull { }
    public void Rescan(FactKind kind, IEnumerable<Fact> facts, string? note = null) { }
    public void Rescan<TFact>(ReadOnlySpan<TFact> facts, string? note = null) where TFact : notnull { }
    public void Rescan<TFact>(ReadOnlySpan<Fact<TFact>> facts, string? note = null) where TFact : notnull { }
    public void Rescan(FactKind kind, ReadOnlySpan<Fact> facts, string? note = null) { }
    public void Retract<TKey>(TKey key, string? note = null) where TKey : IFactKey { }
    public void RetractRange<TKey>(IEnumerable<TKey> keys, string? note = null) where TKey : IFactKey { }
    public void RetractRange<TKey>(ReadOnlySpan<TKey> keys, string? note = null) where TKey : IFactKey { }
    public Task<ChangeCounts> Save(CancellationToken ct) => throw null!;
    public void Dispose() { }
}
#pragma warning restore CR1001

public sealed class PartitionNotFoundException : FactsException
{
    internal PartitionNotFoundException() { }
}

public sealed class PartitionExistsException : FactsException
{
    internal PartitionExistsException() { }
}

public sealed class MigrationRefusedException : FactsException
{
    internal MigrationRefusedException() { }
}

public sealed class DatabaseException : FactsException
{
    internal DatabaseException() { }
    public int SqliteErrorCode => throw null!;
}

public sealed class DamagedDataException : FactsException
{
    internal DamagedDataException() { }
}

public sealed class InputFileException : FactsException
{
    internal InputFileException() { }
    public string Path => throw null!;
}

public abstract class FactsException : Exception
{
    private protected FactsException() { }
}
