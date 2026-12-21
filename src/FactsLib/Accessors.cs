using System.Buffers;
using System.ComponentModel;
using System.Text;
using System.Text.Unicode;
using FactsLib.Generated;
using FactsLib.Native;

namespace FactsLib;

internal enum AccessorKind : byte
{
    Fact = 0,
    Nested = 1,
    Property = 2,
    FilePath = 3,
}

/// <summary>A row in a page of native memory. Its reads keep the page alive.</summary>
internal readonly record struct RowLocation(DataPage Page, uint Row)
{
    internal KindSchema Kind => Page.KindSchema;

    /// <summary>The caller must keep the page alive while it uses the cell.</summary>
    internal PropertyCell GetCell(uint property, bool isFilePath = false) =>
        new(Page.CheckAlive(), Row: Row, Property: property, Kind.OwnerSchema, isFilePath);

    internal T Read<T>(uint property, bool isFilePath = false) where T : notnull
    {
        var codec = PropertyCodec<T>.Required;
        var cell = GetCell(property, isFilePath);
        var value = codec.ReadRequired(in cell);
        GC.KeepAlive(Page);
        return value;
    }

    internal T? ReadOptionalStruct<T>(uint property) where T : struct
    {
        var codec = PropertyCodec<T>.Required;
        var cell = GetCell(property);
        var value = codec.Read(in cell, out var present);
        GC.KeepAlive(Page);
        if (!present)
        {
            return null;
        }
        return value;
    }

    internal T? ReadOptionalClass<T>(uint property) where T : class
    {
        var codec = PropertyCodec<T>.Required;
        var cell = GetCell(property);
        var value = codec.Read(in cell, out _);
        GC.KeepAlive(Page);
        return value;
    }

    internal Accessor<T> GetAccessor<T>(PropertySchema property) where T : notnull =>
        new(Page, row: Row, property: property.NativeId, AccessorKind.Property);

    internal Accessor<T>? GetOptionalAccessor<T>(PropertySchema property) where T : notnull
    {
        if (!IsPresent(property))
        {
            return null;
        }
        return GetAccessor<T>(property);
    }

    /// <summary>Reads a boxed value, or <c>null</c> if an optional property is missing.</summary>
    internal object? ReadBoxed(PropertySchema property, PropertyCodec codec)
    {
        var cell = GetCell(property.NativeId);
        var value = codec.ReadBoxed(in cell);
        GC.KeepAlive(Page);
        if (!property.IsOptional)
        {
            cell.RequirePresent(value is not null);
        }
        return value;
    }

    internal bool IsPresent(PropertySchema property)
    {
        var cell = GetCell(property.NativeId);
        var present = property.Codec.IsPresent(in cell);
        GC.KeepAlive(Page);
        return present;
    }
}

internal sealed class DataPage : IDisposable
{
    private nint _ptr;

    internal DataPage(nint ptr, KindSchema kindSchema)
    {
        _ptr = ptr;
        KindSchema = kindSchema;
    }

    ~DataPage()
    {
        Dispose();
    }

    internal KindSchema KindSchema { get; }

    internal nint CheckAlive()
    {
        var ptr = Volatile.Read(ref _ptr);
        if (ptr == 0)
        {
            throw new ObjectDisposedException("Accessor", "The chunk has ended.");
        }
        return ptr;
    }

    public void Dispose()
    {
        var ptr = Interlocked.Exchange(location1: ref _ptr, value: 0);
        if (ptr != 0)
        {
            NativeMethods.DataFree(ptr);
        }
        GC.SuppressFinalize(this);
    }
}

/// <summary>Reads a fact or property value in place. Query results stay readable; chunk inputs stop working when the chunk ends.</summary>
public readonly struct Accessor<T> : IEquatable<Accessor<T>>, ISpanFormattable, IUtf8SpanFormattable
    where T : notnull
{
    private readonly DataPage? _page;
    private readonly uint _row;
    private readonly uint _property;
    private readonly AccessorKind _kind;

    internal Accessor(DataPage page, uint row, uint property, AccessorKind kind)
    {
        _page = page;
        _row = row;
        _property = property;
        _kind = kind;
    }

    internal void KeepAlive() => GC.KeepAlive(_page);

    internal RowLocation RequireAlive()
    {
        if (_page is null)
        {
            throw new ObjectDisposedException(nameof(Accessor<T>), "Accessor is not initialized.");
        }
        _ = _page.CheckAlive();
        return new RowLocation(_page, Row: _row);
    }

    // The user of a cell calls KeepAlive after its last read of native memory.
    private PropertyCell GetCell()
    {
        var loc = RequireAlive();
        return loc.GetCell(_property, isFilePath: _kind == AccessorKind.FilePath);
    }

    /// <summary>The text or bytes in native memory. The caller calls <see cref="KeepAlive" /> after using them.</summary>
    internal ReadOnlySpan<byte> GetSpan()
    {
        var text = GetCell()
            .GetText();
        return text.AsSpan();
    }

    /// <summary>The file in native memory. The caller calls <see cref="KeepAlive" /> after using it.</summary>
    internal NativeFileData GetNativeFile()
    {
        var cell = GetCell();
        return cell.GetFile();
    }

    /// <summary>The path of the file this accessor reads, in place.</summary>
    internal Accessor<string> GetFilePath()
    {
        var loc = RequireAlive();
        return new Accessor<string>(loc.Page, row: _row, property: _property, AccessorKind.FilePath);
    }

    internal FactValue ToFactValue()
    {
        var codec = PropertyCodec<T>.Required;
        var cell = GetCell();
        var value = codec.CopyCell(in cell);
        KeepAlive();
        return value;
    }

    internal void WriteTo(PropertySink sink)
    {
        var codec = PropertyCodec<T>.Required;
        var cell = GetCell();
        codec.WriteCell(sink, in cell);
        KeepAlive();
    }

    /// <summary>Copies the value into managed memory independent of the engine.</summary>
    public T GetValue()
    {
        var loc = RequireAlive();
        if (PropertyCodec<T>.Instance is not null)
        {
            return loc.Read<T>(_property, isFilePath: _kind == AccessorKind.FilePath);
        }
        if (_kind == AccessorKind.Fact)
        {
            if (loc.Kind.HasByHandReader)
            {
                return (T) loc.Kind.ReadByHand(loc);
            }
            if (FactShape<T>.Registered is { } factShape)
            {
                return factShape.Read(this);
            }
        }
        if (NestedShape<T>.Registered is { } nestedShape)
        {
            return nestedShape.Read(this);
        }
        var message = $"No reader is available for '{typeof(T).FullName}'.";
        throw new InvalidOperationException(message);
    }

    /// <summary>Reads a required property value from this fact, including extra properties.</summary>
    public TValue GetValue<TValue>(PropertyId<T, TValue> property) where TValue : notnull
    {
        var loc = RequireAlive();
        var schema = property.RequireFor(loc.Kind);
        return loc.Read<TValue>(schema.NativeId);
    }

    /// <summary>Reads a required property in place from this fact.</summary>
    public Accessor<TValue> GetAccessor<TValue>(PropertyId<T, TValue> property) where TValue : notnull
    {
        var loc = RequireAlive();
        return loc.GetAccessor<TValue>(property.RequireFor(loc.Kind));
    }

    /// <summary>Reads an optional property in place from this fact, or <c>null</c> if missing.</summary>
    public Accessor<TValue>? GetAccessor<TValue>(OptionalPropertyId<T, TValue> property) where TValue : notnull
    {
        var loc = RequireAlive();
        return loc.GetOptionalAccessor<TValue>(property.RequireFor(loc.Kind));
    }

    internal TValue? ReadOptionalStructProperty<TValue>(OptionalPropertyId<T, TValue> property) where TValue : struct
    {
        var loc = RequireAlive();
        var schema = property.RequireFor(loc.Kind);
        return loc.ReadOptionalStruct<TValue>(schema.NativeId);
    }

    internal TValue? ReadOptionalClassProperty<TValue>(OptionalPropertyId<T, TValue> property) where TValue : class
    {
        var loc = RequireAlive();
        var schema = property.RequireFor(loc.Kind);
        return loc.ReadOptionalClass<TValue>(schema.NativeId);
    }

    internal TValue ReadValueAt<TValue>(int position) where TValue : notnull
    {
        var loc = RequireAlive();
        var property = GetPropertyAt(position);
        return loc.Read<TValue>(property);
    }

    internal TValue? ReadOptionalStructAt<TValue>(int position) where TValue : struct
    {
        var loc = RequireAlive();
        var property = GetPropertyAt(position);
        return loc.ReadOptionalStruct<TValue>(property);
    }

    internal Accessor<TValue> ReadAccessorAt<TValue>(int position) where TValue : notnull
    {
        var loc = RequireAlive();
        var kind = PropertyCodec<TValue>.Instance is null ? AccessorKind.Nested : AccessorKind.Property;
        var property = GetPropertyAt(position);
        return new Accessor<TValue>(loc.Page, row: loc.Row, property: property, kind);
    }

    internal Accessor<TValue>? ReadOptionalAccessorAt<TValue>(int position) where TValue : notnull
    {
        var loc = RequireAlive();
        var leafCount = CompositeLayout.CountLeavesOf<TValue>();
        var start = GetPropertyAt(position);
        foreach (var property in loc.Kind.GetPropertyRange(start, leafCount))
        {
            if (loc.IsPresent(property))
            {
                return ReadAccessorAt<TValue>(position);
            }
        }
        return null;
    }

    private uint GetPropertyAt(int position) => checked(_property + (uint) position);

    /// <inheritdoc />
    public override string ToString()
    {
        if (typeof(T) == typeof(byte[]))
        {
            var hex = Convert.ToHexStringLower(GetSpan());
            KeepAlive();
            return hex;
        }
        var value = GetValue();
        return FormatValue(value);
    }

    private static string FormatValue(T value) => value.ToString() ?? string.Empty;

    /// <inheritdoc />
    public bool Equals(Accessor<T> other)
    {
        if (PropertyCodec<T>.Instance is { } codec)
        {
            var left = GetCell();
            var right = other.GetCell();
            var equal = codec.CellsEqual(left: in left, right: in right);
            KeepAlive();
            other.KeepAlive();
            return equal;
        }
        var leafCount = CompositeLayout.GetLeafCount(typeof(T));
        var locA = RequireAlive();
        var locB = other.RequireAlive();
        var sameLeaves = CompositeLayout.LeavesEqual(
            locA: locA,
            leavesA: locA.Kind.GetPropertyRange(_property, leafCount),
            locB: locB,
            leavesB: locB.Kind.GetPropertyRange(other._property, leafCount));
        return sameLeaves;
    }

    /// <inheritdoc />
    public override bool Equals(object? obj) => obj is Accessor<T> other && Equals(other);

    /// <inheritdoc />
    public override int GetHashCode()
    {
        var hash = new HashCode();
        if (PropertyCodec<T>.Instance is { } codec)
        {
            var cell = GetCell();
            codec.AddCellHash(ref hash, in cell);
            KeepAlive();
            return hash.ToHashCode();
        }
        var loc = RequireAlive();
        var leafCount = CompositeLayout.GetLeafCount(typeof(T));
        var leaves = loc.Kind.GetPropertyRange(_property, leafCount);
        CompositeLayout.AddLeafHashes(ref hash, loc, leaves);
        return hash.ToHashCode();
    }

    /// <summary>Compares two accessors by content.</summary>
    public static bool operator ==(Accessor<T> left, Accessor<T> right) => left.Equals(right);

    /// <summary>Compares two accessors for inequality by content.</summary>
    public static bool operator !=(Accessor<T> left, Accessor<T> right) => !left.Equals(right);

    string IFormattable.ToString(string? format, IFormatProvider? provider)
    {
        if (typeof(T) == typeof(byte[]))
        {
            return ToString();
        }
        var value = GetValue();
        if (value is IFormattable f)
        {
            return f.ToString(format, provider);
        }
        return FormatValue(value);
    }

    bool ISpanFormattable.TryFormat(Span<char> d, out int w, ReadOnlySpan<char> f, IFormatProvider? p)
    {
        if (typeof(T) == typeof(string))
        {
            var utf8 = GetSpan();
            var status = Utf8.ToUtf16(
                source: utf8,
                destination: d,
                bytesRead: out _,
                charsWritten: out w,
                replaceInvalidSequences: false);
            KeepAlive();
            var decoded = status == OperationStatus.Done;
            return decoded;
        }
        if (typeof(T) == typeof(byte[]))
        {
            var bytes = GetSpan();
            var ok = Convert.TryToHexStringLower(bytes, d, out w);
            KeepAlive();
            return ok;
        }
        var value = GetValue();
        if (value is ISpanFormattable sf)
        {
            var formatted = sf.TryFormat(d, out w, f, p);
            return formatted;
        }
        var s = FormatValue(value);
        if (s.AsSpan().TryCopyTo(d))
        {
            w = s.Length;
            return true;
        }
        w = 0;
        return false;
    }

    bool IUtf8SpanFormattable.TryFormat(Span<byte> d, out int w, ReadOnlySpan<char> f, IFormatProvider? p)
    {
        if (typeof(T) == typeof(string))
        {
            var utf8 = GetSpan();
            var ok = utf8.TryCopyTo(d);
            w = ok ? utf8.Length : 0;
            KeepAlive();
            return ok;
        }
        if (typeof(T) == typeof(byte[]))
        {
            var bytes = GetSpan();
            var ok = Convert.TryToHexStringLower(bytes, d, out w);
            KeepAlive();
            return ok;
        }
        var value = GetValue();
        if (value is IUtf8SpanFormattable uf)
        {
            var formatted = uf.TryFormat(d, out w, f, p);
            return formatted;
        }
        var s = FormatValue(value);
        var status = Utf8.FromUtf16(
            source: s.AsSpan(),
            destination: d,
            charsRead: out _,
            bytesWritten: out w,
            replaceInvalidSequences: false);
        var encoded = status == OperationStatus.Done;
        return encoded;
    }
}

/// <summary>Reads a fact of an untyped kind in place. Query results stay readable; chunk inputs stop working when the chunk ends.</summary>
public readonly struct Accessor : IEquatable<Accessor>
{
    private readonly DataPage? _page;
    private readonly uint _row;

    internal Accessor(DataPage page, uint row)
    {
        _page = page;
        _row = row;
    }

    internal void KeepAlive() => GC.KeepAlive(_page);

    /// <summary>The fact kind of this row.</summary>
    public FactKind Kind
    {
        get
        {
            if (_page is null)
            {
                return default;
            }
            return new FactKind(_page.KindSchema);
        }
    }

    internal RowLocation RequireAlive()
    {
        if (_page is null)
        {
            throw new ObjectDisposedException(nameof(Accessor), "Accessor is not initialized.");
        }
        _ = _page.CheckAlive();
        return new RowLocation(_page, Row: _row);
    }

    /// <summary>Reads a required property value.</summary>
    public T GetValue<T>(PropertyId<T> property) where T : notnull
    {
        var loc = RequireAlive();
        var schema = property.RequireFor(loc.Kind);
        return loc.Read<T>(schema.NativeId);
    }

    /// <summary>Reads a required property in place.</summary>
    public Accessor<T> GetAccessor<T>(PropertyId<T> property) where T : notnull
    {
        var loc = RequireAlive();
        return loc.GetAccessor<T>(property.RequireFor(loc.Kind));
    }

    /// <summary>Reads an optional property in place, or <c>null</c> if missing.</summary>
    public Accessor<T>? GetAccessor<T>(OptionalPropertyId<T> property) where T : notnull
    {
        var loc = RequireAlive();
        return loc.GetOptionalAccessor<T>(property.RequireFor(loc.Kind));
    }

    internal T? ReadOptionalStructProperty<T>(OptionalPropertyId<T> property) where T : struct
    {
        var loc = RequireAlive();
        var schema = property.RequireFor(loc.Kind);
        return loc.ReadOptionalStruct<T>(schema.NativeId);
    }

    internal T? ReadOptionalClassProperty<T>(OptionalPropertyId<T> property) where T : class
    {
        var loc = RequireAlive();
        var schema = property.RequireFor(loc.Kind);
        return loc.ReadOptionalClass<T>(schema.NativeId);
    }

    /// <inheritdoc />
    public override string ToString()
    {
        var loc = RequireAlive();
        var sb = new StringBuilder();
        sb.Append(loc.Kind.Name)
            .Append(" { ");
        var separator = string.Empty;
        foreach (var property in loc.Kind.Properties)
        {
            var value = loc.ReadBoxed(property, property.Codec);
            sb.Append(separator)
                .Append(property.Name)
                .Append(" = ")
                .Append(value ?? "null");
            separator = ", ";
        }
        sb.Append(" }");
        return sb.ToString();
    }

    /// <inheritdoc />
    public bool Equals(Accessor other)
    {
        var locA = RequireAlive();
        var locB = other.RequireAlive();
        if (!ReferenceEquals(objA: locA.Kind, objB: locB.Kind))
        {
            return false;
        }
        var sameLeaves = CompositeLayout.LeavesEqual(
            locA: locA,
            leavesA: locA.Kind.AllProperties,
            locB: locB,
            leavesB: locB.Kind.AllProperties);
        return sameLeaves;
    }

    /// <inheritdoc />
    public override bool Equals(object? obj) => obj is Accessor other && Equals(other);

    /// <inheritdoc />
    public override int GetHashCode()
    {
        var loc = RequireAlive();
        var hash = new HashCode();
        hash.Add(loc.Kind.Name, StringComparer.Ordinal);
        CompositeLayout.AddLeafHashes(ref hash, loc, loc.Kind.AllProperties);
        return hash.ToHashCode();
    }

    /// <summary>Compares two accessors by content.</summary>
    public static bool operator ==(Accessor left, Accessor right) => left.Equals(right);

    /// <summary>Compares two accessors for inequality by content.</summary>
    public static bool operator !=(Accessor left, Accessor right) => !left.Equals(right);
}

/// <summary>Extension methods for reading optional struct properties.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public static class OptionalStructValues
{
    extension(Accessor accessor)
    {
        /// <summary>Reads an optional value-type property, or <c>null</c> if missing.</summary>
        public T? GetValue<T>(OptionalPropertyId<T> property) where T : struct =>
            accessor.ReadOptionalStructProperty(property);
    }

    extension<TFact>(Accessor<TFact> accessor) where TFact : notnull
    {
        /// <summary>Reads an optional value-type property, or <c>null</c> if missing.</summary>
        public T? GetValue<T>(OptionalPropertyId<TFact, T> property) where T : struct =>
            accessor.ReadOptionalStructProperty(property);
    }
}

/// <summary>Extension methods for reading optional reference-type properties.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public static class OptionalClassValues
{
    extension(Accessor accessor)
    {
        /// <summary>Reads an optional reference-type property, or <c>null</c> if missing.</summary>
        public T? GetValue<T>(OptionalPropertyId<T> property) where T : class =>
            accessor.ReadOptionalClassProperty(property);
    }

    extension<TFact>(Accessor<TFact> accessor) where TFact : notnull
    {
        /// <summary>Reads an optional reference-type property, or <c>null</c> if missing.</summary>
        public T? GetValue<T>(OptionalPropertyId<TFact, T> property) where T : class =>
            accessor.ReadOptionalClassProperty(property);
    }
}

/// <summary>Extension members for <see cref="Accessor{T}" /> of <see cref="string" />.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public static class TextAccessors
{
    extension(Accessor<string> text)
    {
        /// <summary>The UTF-8 bytes of this text inside the engine's memory.</summary>
        public ReadOnlySpan<byte> Utf8 => text.GetSpan();
    }
}

/// <summary>Extension members for <see cref="Accessor{T}" /> of <see cref="T:byte[]" />.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public static class BytesAccessors
{
    extension(Accessor<byte[]> bytes)
    {
        /// <summary>The raw bytes inside the engine's memory.</summary>
        public ReadOnlySpan<byte> Span => bytes.GetSpan();
    }
}

/// <summary>Extension members for <see cref="Accessor{T}" /> of <see cref="FileContent" />.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public static class FileAccessors
{
    extension(Accessor<FileContent> file)
    {
        /// <summary>The declared input folder, or <c>null</c> for a file written by a job.</summary>
        public InputFolder? Folder
        {
            get
            {
                var loc = file.RequireAlive();
                var native = file.GetNativeFile();
                var folder = native.GetInputFolder(loc.Kind.OwnerSchema);
                file.KeepAlive();
                return folder;
            }
        }

        /// <summary>The file path relative to the folder as an in-place text accessor.</summary>
        public Accessor<string> Path => file.GetFilePath();

        /// <summary>The file size in bytes.</summary>
        public long Size
        {
            get
            {
                var size = file.GetNativeFile().File.Size;
                file.KeepAlive();
                return size;
            }
        }

        /// <summary>The file's last modification time in UTC.</summary>
        public DateTimeOffset ModifiedAt
        {
            get
            {
                var modifiedAt = PropertyCodec.FromUnixTicks(file.GetNativeFile().File.ModifiedAt.Ticks);
                file.KeepAlive();
                return modifiedAt;
            }
        }

        /// <summary>The BLAKE3-256 hash of the file's contents.</summary>
        public Hash<byte[]> Hash
        {
            get
            {
                var hash = file.GetNativeFile().ContentHash;
                file.KeepAlive();
                return hash;
            }
        }
    }
}
