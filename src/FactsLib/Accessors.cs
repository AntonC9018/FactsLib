using System.Buffers;
using System.ComponentModel;
using System.Runtime.CompilerServices;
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

internal readonly record struct AccessorLocation(DataPage Page, uint Row, uint Property);

internal readonly record struct RowLocation(DataPage Page, uint Row);

internal readonly record struct NativeFileData(NativeText Folder, NativeText Path, NativeFile File);

internal sealed class DataPage : IDisposable
{
    private nint _ptr;
    private bool _disposed;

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
        if (_disposed)
        {
            throw new ObjectDisposedException("Accessor", "The query has moved past this page.");
        }
        var ptr = Volatile.Read(ref _ptr);
        if (ptr == 0)
        {
            throw new ObjectDisposedException("Accessor", "The query has moved past this page.");
        }
        return ptr;
    }

    public void Dispose()
    {
        _disposed = true;
        var ptr = Interlocked.Exchange(location1: ref _ptr, value: 0);
        if (ptr != 0)
        {
            NativeMethods.DataFree(ptr);
        }
        GC.SuppressFinalize(this);
    }
}

/// <summary>Reads a fact or property value in place until the query moves to its next page.</summary>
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

    internal AccessorLocation RequireAlive()
    {
        if (_page is null)
        {
            throw new ObjectDisposedException(nameof(Accessor<T>), "Accessor is not initialized.");
        }
        _ = _page.CheckAlive();
        return new AccessorLocation(_page, Row: _row, Property: _property);
    }

    internal ReadOnlySpan<byte> GetUtf8Span()
    {
        var loc = RequireAlive();
        var data = loc.Page.CheckAlive();
        if (_kind == AccessorKind.FilePath)
        {
            var fileCode = NativeMethods.GetFile(
                data,
                table: 0,
                property: loc.Property,
                row: loc.Row,
                folder: out _,
                path: out var path,
                fullPath: out _,
                file: out _,
                present: out var p);
            NativeCall.ThrowIfErrorCode(fileCode);
            if (p == 0)
            {
                throw new EngineBugException("File path is missing on a non-optional file accessor.");
            }
            return path.AsSpan();
        }
        var code = NativeMethods.GetText(
            data,
            table: 0,
            property: loc.Property,
            row: loc.Row,
            value: out var text,
            present: out var present);
        NativeCall.ThrowIfErrorCode(code);
        if (present == 0)
        {
            throw new EngineBugException("Text value is missing on a non-optional accessor.");
        }
        return text.AsSpan();
    }

    internal ReadOnlySpan<byte> GetBytesSpan()
    {
        var loc = RequireAlive();
        var data = loc.Page.CheckAlive();
        var code = NativeMethods.GetText(
            data,
            table: 0,
            property: loc.Property,
            row: loc.Row,
            value: out var text,
            present: out var present);
        NativeCall.ThrowIfErrorCode(code);
        if (present == 0)
        {
            throw new EngineBugException("Bytes value is missing on a non-optional accessor.");
        }
        return text.AsSpan();
    }

    internal NativeFileData GetNativeFile()
    {
        var loc = RequireAlive();
        var data = loc.Page.CheckAlive();
        var code = NativeMethods.GetFile(
            data,
            table: 0,
            property: loc.Property,
            row: loc.Row,
            folder: out var folder,
            path: out var path,
            fullPath: out _,
            file: out var file,
            present: out var present);
        NativeCall.ThrowIfErrorCode(code);
        if (present == 0)
        {
            throw new EngineBugException("File value is missing on a non-optional accessor.");
        }
        return new NativeFileData(Folder: folder, Path: path, File: file);
    }

    /// <summary>Copies the value into managed memory independent of the engine.</summary>
    public T GetValue()
    {
        var loc = RequireAlive();
        var data = loc.Page.CheckAlive();

        if (typeof(T) == typeof(string))
        {
            var str = Encoding.UTF8.GetString(GetUtf8Span());
            return Unsafe.As<string, T>(ref str);
        }
        if (typeof(T) == typeof(byte[]))
        {
            var bytes = GetBytesSpan().ToArray();
            return Unsafe.As<byte[], T>(ref bytes);
        }
        if (PropertyCodec.IsSupportedLeafType(typeof(T)))
        {
            return PropertyCodec.ReadValue<T>(
                data,
                row: loc.Row,
                property: loc.Property,
                loc.Page.KindSchema.OwnerSchema);
        }
        if (_kind == AccessorKind.Fact && FactShape<T>.Registered is { } factShape)
        {
            return factShape.Read(this);
        }
        if (NestedShape<T>.Registered is { } nestedShape)
        {
            return nestedShape.Read(this);
        }
        if (_kind == AccessorKind.Fact && loc.Page.KindSchema.HasByHandReader)
        {
            return (T) loc.Page.KindSchema.ReadByHand(data, loc.Row);
        }
        var message = $"No reader is available for '{typeof(T).FullName}'.";
        throw new InvalidOperationException(message);
    }

    /// <summary>Reads a required property value from this fact, including extra properties.</summary>
    public TValue GetValue<TValue>(PropertyId<T, TValue> property) where TValue : notnull
    {
        var loc = RequireAlive();
        var prop = property.RequireFor(loc.Page.KindSchema);
        var data = loc.Page.CheckAlive();
        return PropertyCodec.ReadValue<TValue>(
            data,
            row: loc.Row,
            property: prop.NativeId,
            loc.Page.KindSchema.OwnerSchema);
    }

    /// <summary>Reads a required property in place from this fact.</summary>
    public Accessor<TValue> GetAccessor<TValue>(PropertyId<T, TValue> property) where TValue : notnull
    {
        var loc = RequireAlive();
        var prop = property.RequireFor(loc.Page.KindSchema);
        return new Accessor<TValue>(loc.Page, row: loc.Row, property: prop.NativeId, AccessorKind.Property);
    }

    /// <summary>Reads an optional property in place from this fact, or <c>null</c> if missing.</summary>
    public Accessor<TValue>? GetAccessor<TValue>(OptionalPropertyId<T, TValue> property) where TValue : notnull
    {
        var loc = RequireAlive();
        var prop = property.RequireFor(loc.Page.KindSchema);
        var data = loc.Page.CheckAlive();
        var present = PropertyCodec.IsPresent(
            data,
            row: loc.Row,
            property: prop.NativeId,
            prop.Descriptor.Type,
            prop.Descriptor.Keep);
        if (!present)
        {
            return null;
        }
        return new Accessor<TValue>(loc.Page, row: loc.Row, property: prop.NativeId, AccessorKind.Property);
    }

    internal TValue ReadValueAt<TValue>(int position) where TValue : notnull
    {
        var loc = RequireAlive();
        var data = loc.Page.CheckAlive();
        var propertyId = checked(loc.Property + (uint) position);
        return PropertyCodec.ReadValue<TValue>(
            data,
            row: loc.Row,
            property: propertyId,
            loc.Page.KindSchema.OwnerSchema);
    }

    internal TValue? ReadOptionalStructAt<TValue>(int position) where TValue : struct
    {
        var loc = RequireAlive();
        var data = loc.Page.CheckAlive();
        var propertyId = checked(loc.Property + (uint) position);
        return PropertyCodec.ReadOptionalStruct<TValue>(
            data,
            row: loc.Row,
            property: propertyId,
            loc.Page.KindSchema.OwnerSchema);
    }

    internal Accessor<TValue> ReadAccessorAt<TValue>(int position) where TValue : notnull
    {
        var loc = RequireAlive();
        var kind = AccessorKind.Nested;
        if (PropertyCodec.IsSupportedLeafType(typeof(TValue)))
        {
            kind = AccessorKind.Property;
        }
        var propertyId = checked(loc.Property + (uint) position);
        return new Accessor<TValue>(loc.Page, row: loc.Row, property: propertyId, kind);
    }

    internal Accessor<TValue>? ReadOptionalAccessorAt<TValue>(int position) where TValue : notnull
    {
        var loc = RequireAlive();
        var data = loc.Page.CheckAlive();
        var propIndex = checked(loc.Property + (uint) position);
        if (propIndex >= loc.Page.KindSchema.Properties.Count)
        {
            var message = $"Property index {propIndex} is out of range for kind '{loc.Page.KindSchema.Name}'.";
            throw new EngineBugException(message);
        }
        var prop = loc.Page.KindSchema.Properties[(int) propIndex];
        var present = PropertyCodec.IsPresent(
            data,
            row: loc.Row,
            property: prop.NativeId,
            prop.Descriptor.Type,
            prop.Descriptor.Keep);
        if (!present)
        {
            return null;
        }
        var kind = AccessorKind.Nested;
        if (PropertyCodec.IsSupportedLeafType(typeof(TValue)))
        {
            kind = AccessorKind.Property;
        }
        return new Accessor<TValue>(loc.Page, row: loc.Row, property: prop.NativeId, kind);
    }

    internal TValue? ReadOptionalStructProperty<TValue>(OptionalPropertyId<T, TValue> property)
        where TValue : struct
    {
        var loc = RequireAlive();
        var prop = property.RequireFor(loc.Page.KindSchema);
        var data = loc.Page.CheckAlive();
        return PropertyCodec.ReadOptionalStruct<TValue>(
            data,
            row: loc.Row,
            property: prop.NativeId,
            loc.Page.KindSchema.OwnerSchema);
    }

    internal TValue? ReadOptionalClassProperty<TValue>(OptionalPropertyId<T, TValue> property)
        where TValue : class
    {
        var loc = RequireAlive();
        var prop = property.RequireFor(loc.Page.KindSchema);
        var data = loc.Page.CheckAlive();
        var result = PropertyCodec.ReadValueCore<TValue>(
            data,
            row: loc.Row,
            property: prop.NativeId,
            loc.Page.KindSchema.OwnerSchema,
            out var present);
        if (present)
        {
            return result;
        }
        return null;
    }

    /// <inheritdoc />
    public override string ToString()
    {
        if (typeof(T) == typeof(string))
        {
            return Encoding.UTF8.GetString(GetUtf8Span());
        }
        if (typeof(T) == typeof(byte[]))
        {
            return Convert.ToHexStringLower(GetBytesSpan());
        }
        var valueText = GetValue().ToString();
        if (valueText is not null)
        {
            return valueText;
        }
        return string.Empty;
    }

    /// <inheritdoc />
    public bool Equals(Accessor<T> other)
    {
        if (typeof(T) == typeof(string))
        {
            var sameText = GetUtf8Span().SequenceEqual(other.GetUtf8Span());
            return sameText;
        }
        if (typeof(T) == typeof(byte[]))
        {
            var sameBytes = GetBytesSpan().SequenceEqual(other.GetBytesSpan());
            return sameBytes;
        }
        if (typeof(T) == typeof(FileContent))
        {
            var a = GetNativeFile();
            var b = other.GetNativeFile();
            if (!a.Folder.AsSpan().SequenceEqual(b.Folder.AsSpan()))
            {
                return false;
            }
            if (!a.Path.AsSpan().SequenceEqual(b.Path.AsSpan()))
            {
                return false;
            }
            if (a.File.Size != b.File.Size)
            {
                return false;
            }
            if (a.File.ModifiedAt.Ticks != b.File.ModifiedAt.Ticks)
            {
                return false;
            }
            var aHash = a.File.Hash;
            var bHash = b.File.Hash;
            ReadOnlySpan<byte> hashA = aHash.Bytes;
            ReadOnlySpan<byte> hashB = bHash.Bytes;
            if (hashA.SequenceEqual(hashB))
            {
                return true;
            }
            return false;
        }
        var equal = EqualityComparer<T>.Default.Equals(GetValue(), other.GetValue());
        if (equal)
        {
            return true;
        }
        return false;
    }

    /// <inheritdoc />
    public override bool Equals(object? obj)
    {
        if (obj is Accessor<T> other)
        {
            var equal = Equals(other);
            return equal;
        }
        return false;
    }

    /// <inheritdoc />
    public override int GetHashCode()
    {
        if (typeof(T) == typeof(string))
        {
            var hc = new HashCode();
            hc.AddBytes(GetUtf8Span());
            return hc.ToHashCode();
        }
        if (typeof(T) == typeof(byte[]))
        {
            var hc = new HashCode();
            hc.AddBytes(GetBytesSpan());
            return hc.ToHashCode();
        }
        if (typeof(T) == typeof(FileContent))
        {
            var a = GetNativeFile();
            var aHash = a.File.Hash;
            var hc = new HashCode();
            hc.AddBytes(a.Folder.AsSpan());
            hc.AddBytes(a.Path.AsSpan());
            hc.Add(a.File.Size);
            hc.Add(a.File.ModifiedAt.Ticks);
            hc.AddBytes(aHash.Bytes);
            return hc.ToHashCode();
        }
        return EqualityComparer<T>.Default.GetHashCode(GetValue());
    }

    /// <summary>Compares two accessors by content.</summary>
    public static bool operator ==(Accessor<T> left, Accessor<T> right) => left.Equals(right);

    /// <summary>Compares two accessors for inequality by content.</summary>
    public static bool operator !=(Accessor<T> left, Accessor<T> right) => !left.Equals(right);

    string IFormattable.ToString(string? format, IFormatProvider? provider)
    {
        if (typeof(T) == typeof(string) || typeof(T) == typeof(byte[]))
        {
            return ToString();
        }
        var value = GetValue();
        if (value is IFormattable f)
        {
            return f.ToString(format, provider);
        }
        var formattableText = value.ToString();
        if (formattableText is not null)
        {
            return formattableText;
        }
        return string.Empty;
    }

    bool ISpanFormattable.TryFormat(Span<char> d, out int w, ReadOnlySpan<char> f, IFormatProvider? p)
    {
        if (typeof(T) == typeof(string))
        {
            var utf8 = GetUtf8Span();
            var status = Utf8.ToUtf16(
                source: utf8,
                destination: d,
                bytesRead: out _,
                charsWritten: out w,
                replaceInvalidSequences: false);
            if (status == OperationStatus.Done)
            {
                return true;
            }
            return false;
        }
        if (typeof(T) == typeof(byte[]))
        {
            var bytes = GetBytesSpan();
            if (Convert.TryToHexStringLower(bytes, d, out w))
            {
                return true;
            }
            return false;
        }
        var value = GetValue();
        if (value is ISpanFormattable sf)
        {
            if (sf.TryFormat(d, out w, f, p))
            {
                return true;
            }
            return false;
        }
        var s = value.ToString() ?? string.Empty;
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
            var utf8 = GetUtf8Span();
            if (utf8.TryCopyTo(d))
            {
                w = utf8.Length;
                return true;
            }
            w = 0;
            return false;
        }
        if (typeof(T) == typeof(byte[]))
        {
            var bytes = GetBytesSpan();
            if (Convert.TryToHexStringLower(bytes, d, out w))
            {
                return true;
            }
            return false;
        }
        var value = GetValue();
        if (value is IUtf8SpanFormattable uf)
        {
            if (uf.TryFormat(d, out w, f, p))
            {
                return true;
            }
            return false;
        }
        var s = value.ToString() ?? string.Empty;
        var status = Utf8.FromUtf16(
            source: s.AsSpan(),
            destination: d,
            charsRead: out _,
            bytesWritten: out w,
            replaceInvalidSequences: false);
        if (status == OperationStatus.Done)
        {
            return true;
        }
        return false;
    }
}

/// <summary>Reads a fact of an untyped kind in place until the query moves to its next page.</summary>
public readonly struct Accessor : IEquatable<Accessor>
{
    private readonly DataPage? _page;
    private readonly uint _row;

    internal Accessor(DataPage page, uint row)
    {
        _page = page;
        _row = row;
    }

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
        var prop = property.RequireFor(loc.Page.KindSchema);
        var data = loc.Page.CheckAlive();
        return PropertyCodec.ReadValue<T>(
            data,
            row: loc.Row,
            property: prop.NativeId,
            loc.Page.KindSchema.OwnerSchema);
    }

    /// <summary>Reads a required property in place.</summary>
    public Accessor<T> GetAccessor<T>(PropertyId<T> property) where T : notnull
    {
        var loc = RequireAlive();
        var prop = property.RequireFor(loc.Page.KindSchema);
        return new Accessor<T>(loc.Page, row: loc.Row, property: prop.NativeId, AccessorKind.Property);
    }

    /// <summary>Reads an optional property in place, or <c>null</c> if missing.</summary>
    public Accessor<T>? GetAccessor<T>(OptionalPropertyId<T> property) where T : notnull
    {
        var loc = RequireAlive();
        var prop = property.RequireFor(loc.Page.KindSchema);
        var data = loc.Page.CheckAlive();
        var present = PropertyCodec.IsPresent(
            data,
            row: loc.Row,
            property: prop.NativeId,
            prop.Descriptor.Type,
            prop.Descriptor.Keep);
        if (!present)
        {
            return null;
        }
        return new Accessor<T>(loc.Page, row: loc.Row, property: prop.NativeId, AccessorKind.Property);
    }

    internal T? ReadOptionalStructProperty<T>(OptionalPropertyId<T> property) where T : struct
    {
        var loc = RequireAlive();
        var prop = property.RequireFor(loc.Page.KindSchema);
        var data = loc.Page.CheckAlive();
        return PropertyCodec.ReadOptionalStruct<T>(
            data,
            row: loc.Row,
            property: prop.NativeId,
            loc.Page.KindSchema.OwnerSchema);
    }

    internal T? ReadOptionalClassProperty<T>(OptionalPropertyId<T> property) where T : class
    {
        var loc = RequireAlive();
        var prop = property.RequireFor(loc.Page.KindSchema);
        var data = loc.Page.CheckAlive();
        var result = PropertyCodec.ReadValueCore<T>(
            data,
            row: loc.Row,
            property: prop.NativeId,
            loc.Page.KindSchema.OwnerSchema,
            out var present);
        if (present)
        {
            return result;
        }
        return null;
    }

    /// <inheritdoc />
    public override string ToString()
    {
        var loc = RequireAlive();
        var data = loc.Page.CheckAlive();
        var sb = new StringBuilder();
        sb.Append(loc.Page.KindSchema.Name)
            .Append(" { ");
        for (var i = 0; i < loc.Page.KindSchema.Properties.Count; i++)
        {
            if (i > 0)
            {
                sb.Append(", ");
            }
            var prop = loc.Page.KindSchema.Properties[i];
            sb.Append(prop.Name)
                .Append(" = ");
            var present = !prop.IsOptional
                || PropertyCodec.IsPresent(
                    data,
                    row: loc.Row,
                    property: prop.NativeId,
                    prop.Descriptor.Type,
                    prop.Descriptor.Keep);
            if (!present)
            {
                sb.Append("null");
            }
            else
            {
                var value = PropertyCodec.ReadValueBoxed(
                    data,
                    row: loc.Row,
                    property: prop.NativeId,
                    prop.ClrType,
                    loc.Page.KindSchema.OwnerSchema);
                sb.Append(value);
            }
        }
        sb.Append(" }");
        return sb.ToString();
    }

    /// <inheritdoc />
    public bool Equals(Accessor other)
    {
        if (_page is null && other._page is null)
        {
            return true;
        }
        if (_page is null || other._page is null)
        {
            return false;
        }
        if (!ReferenceEquals(objA: _page.KindSchema, objB: other._page.KindSchema))
        {
            return false;
        }
        var dataA = _page.CheckAlive();
        var dataB = other._page.CheckAlive();
        var schema = _page.KindSchema.OwnerSchema;
        foreach (var prop in _page.KindSchema.Properties)
        {
            var presentA = PropertyCodec.IsPresent(
                dataA,
                row: _row,
                property: prop.NativeId,
                prop.Descriptor.Type,
                prop.Descriptor.Keep);
            var presentB = PropertyCodec.IsPresent(
                dataB,
                row: other._row,
                property: prop.NativeId,
                prop.Descriptor.Type,
                prop.Descriptor.Keep);
            if (presentA != presentB)
            {
                return false;
            }
            if (!presentA)
            {
                continue;
            }
            var valA = PropertyCodec.ReadValueBoxed(
                dataA,
                row: _row,
                property: prop.NativeId,
                prop.ClrType,
                schema);
            var valB = PropertyCodec.ReadValueBoxed(
                dataB,
                row: other._row,
                property: prop.NativeId,
                prop.ClrType,
                schema);
            if (valA is byte[] ba && valB is byte[] bb)
            {
                if (!ba.AsSpan().SequenceEqual(bb))
                {
                    return false;
                }
            }
            else if (!Equals(valA, valB))
            {
                return false;
            }
        }
        return true;
    }

    /// <inheritdoc />
    public override bool Equals(object? obj)
    {
        if (obj is Accessor other)
        {
            var equal = Equals(other);
            return equal;
        }
        return false;
    }

    /// <inheritdoc />
    public override int GetHashCode()
    {
        var loc = RequireAlive();
        var data = loc.Page.CheckAlive();
        var hc = new HashCode();
        hc.Add(loc.Page.KindSchema.Name, StringComparer.Ordinal);
        foreach (var prop in loc.Page.KindSchema.Properties)
        {
            var present = PropertyCodec.IsPresent(
                data,
                row: loc.Row,
                property: prop.NativeId,
                prop.Descriptor.Type,
                prop.Descriptor.Keep);
            hc.Add(present);
            if (!present)
            {
                continue;
            }
            var val = PropertyCodec.ReadValueBoxed(
                data,
                row: loc.Row,
                property: prop.NativeId,
                prop.ClrType,
                loc.Page.KindSchema.OwnerSchema);
            if (val is byte[] b)
            {
                hc.AddBytes(b);
            }
            else
            {
                hc.Add(val);
            }
        }
        return hc.ToHashCode();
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
        public ReadOnlySpan<byte> Utf8 => text.GetUtf8Span();
    }
}

/// <summary>Extension members for <see cref="Accessor{T}" /> of <see cref="T:byte[]" />.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public static class BytesAccessors
{
    extension(Accessor<byte[]> bytes)
    {
        /// <summary>The raw bytes inside the engine's memory.</summary>
        public ReadOnlySpan<byte> Span => bytes.GetBytesSpan();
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
                if (native.Folder.Length == 0)
                {
                    return null;
                }
                return loc.Page.KindSchema.OwnerSchema.GetInputFolder(native.Folder.ToString());
            }
        }

        /// <summary>The file path relative to the folder as an in-place text accessor.</summary>
        public Accessor<string> Path
        {
            get
            {
                var loc = file.RequireAlive();
                return new Accessor<string>(loc.Page, row: loc.Row, property: loc.Property, AccessorKind.FilePath);
            }
        }

        /// <summary>The file size in bytes.</summary>
        public long Size => file.GetNativeFile().File.Size;

        /// <summary>The file's last modification time in UTC.</summary>
        public DateTimeOffset ModifiedAt =>
            PropertyCodec.FromUnixTicks(file.GetNativeFile().File.ModifiedAt.Ticks);

        /// <summary>The BLAKE3-256 hash of the file's contents.</summary>
        public Hash<byte[]> Hash
        {
            get
            {
                var native = file.GetNativeFile();
                var nativeFile = native.File;
                return new Hash<byte[]>(in nativeFile.Hash);
            }
        }
    }
}
