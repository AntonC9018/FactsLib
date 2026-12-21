using System.Buffers;
using System.Collections.Concurrent;
using System.ComponentModel;
using System.Reflection;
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
                rowSet: 0,
                property: loc.Property,
                row: loc.Row,
                folder: out _,
                path: out var path,
                fullPath: out _,
                file: out _,
                present: out var p);
            GC.KeepAlive(loc.Page);
            NativeCall.ThrowIfErrorCode(fileCode);
            if (p == 0)
            {
                throw new EngineBugException("File path is missing on a non-optional file accessor.");
            }
            return path.AsSpan();
        }
        var code = NativeMethods.GetText(
            data,
            rowSet: 0,
            property: loc.Property,
            row: loc.Row,
            value: out var text,
            present: out var present);
        GC.KeepAlive(loc.Page);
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
            rowSet: 0,
            property: loc.Property,
            row: loc.Row,
            value: out var text,
            present: out var present);
        GC.KeepAlive(loc.Page);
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
            rowSet: 0,
            property: loc.Property,
            row: loc.Row,
            folder: out var folder,
            path: out var path,
            fullPath: out _,
            file: out var file,
            present: out var present);
        GC.KeepAlive(loc.Page);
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
            GC.KeepAlive(loc.Page);
            return Unsafe.As<string, T>(ref str);
        }
        if (typeof(T) == typeof(byte[]))
        {
            var bytes = GetBytesSpan().ToArray();
            GC.KeepAlive(loc.Page);
            return Unsafe.As<byte[], T>(ref bytes);
        }
        if (PropertyCodec.IsSupportedLeafType(typeof(T)))
        {
            var leafValue = PropertyCodec.ReadValue<T>(
                data,
                row: loc.Row,
                property: loc.Property,
                loc.Page.KindSchema.OwnerSchema);
            GC.KeepAlive(loc.Page);
            return leafValue;
        }
        if (_kind == AccessorKind.Fact)
        {
            if (loc.Page.KindSchema.HasByHandReader)
            {
                var byHandValue = (T) loc.Page.KindSchema.ReadByHand(data, loc.Row);
                GC.KeepAlive(loc.Page);
                return byHandValue;
            }
            if (FactShape<T>.Registered is { } factShape)
            {
                var factValue = factShape.Read(this);
                GC.KeepAlive(loc.Page);
                return factValue;
            }
        }
        if (NestedShape<T>.Registered is { } nestedShape)
        {
            var nestedValue = nestedShape.Read(this);
            GC.KeepAlive(loc.Page);
            return nestedValue;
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
        var value = PropertyCodec.ReadValue<TValue>(
            data,
            row: loc.Row,
            property: prop.NativeId,
            loc.Page.KindSchema.OwnerSchema);
        GC.KeepAlive(loc.Page);
        return value;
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
        GC.KeepAlive(loc.Page);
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
        var value = PropertyCodec.ReadValue<TValue>(
            data,
            row: loc.Row,
            property: propertyId,
            loc.Page.KindSchema.OwnerSchema);
        GC.KeepAlive(loc.Page);
        return value;
    }

    internal TValue? ReadOptionalStructAt<TValue>(int position) where TValue : struct
    {
        var loc = RequireAlive();
        var data = loc.Page.CheckAlive();
        var propertyId = checked(loc.Property + (uint) position);
        var value = PropertyCodec.ReadOptionalStruct<TValue>(
            data,
            row: loc.Row,
            property: propertyId,
            loc.Page.KindSchema.OwnerSchema);
        GC.KeepAlive(loc.Page);
        return value;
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
        var start = checked(loc.Property + (uint) position);
        var isLeaf = PropertyCodec.IsSupportedLeafType(typeof(TValue));
        var leafCount = isLeaf ? 1 : CompositeLayout.GetLeafCount(typeof(TValue));
        var properties = loc.Page.KindSchema.Properties;
        var end = (long) start + leafCount;
        if (end > properties.Count)
        {
            var message = $"Property range [{start}..{end}) is out of range for kind '{loc.Page.KindSchema.Name}'.";
            throw new EngineBugException(message);
        }
        var anyPresent = false;
        for (var i = 0; i < leafCount; i++)
        {
            var prop = properties[(int) start + i];
            if (PropertyCodec.IsPresent(
                    data,
                    row: loc.Row,
                    property: prop.NativeId,
                    prop.Descriptor.Type,
                    prop.Descriptor.Keep))
            {
                anyPresent = true;
                break;
            }
        }
        GC.KeepAlive(loc.Page);
        if (!anyPresent)
        {
            return null;
        }
        var firstProp = properties[(int) start];
        var kind = isLeaf ? AccessorKind.Property : AccessorKind.Nested;
        return new Accessor<TValue>(loc.Page, row: loc.Row, property: firstProp.NativeId, kind);
    }

    internal TValue? ReadOptionalStructProperty<TValue>(OptionalPropertyId<T, TValue> property)
        where TValue : struct
    {
        var loc = RequireAlive();
        var prop = property.RequireFor(loc.Page.KindSchema);
        var data = loc.Page.CheckAlive();
        var value = PropertyCodec.ReadOptionalStruct<TValue>(
            data,
            row: loc.Row,
            property: prop.NativeId,
            loc.Page.KindSchema.OwnerSchema);
        GC.KeepAlive(loc.Page);
        return value;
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
        GC.KeepAlive(loc.Page);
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
            var text = Encoding.UTF8.GetString(GetUtf8Span());
            GC.KeepAlive(_page);
            return text;
        }
        if (typeof(T) == typeof(byte[]))
        {
            var hex = Convert.ToHexStringLower(GetBytesSpan());
            GC.KeepAlive(_page);
            return hex;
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
            GC.KeepAlive(_page);
            GC.KeepAlive(other._page);
            return sameText;
        }
        if (typeof(T) == typeof(byte[]))
        {
            var sameBytes = GetBytesSpan().SequenceEqual(other.GetBytesSpan());
            GC.KeepAlive(_page);
            GC.KeepAlive(other._page);
            return sameBytes;
        }
        if (typeof(T) == typeof(FileContent))
        {
            var a = GetNativeFile();
            var b = other.GetNativeFile();
            var fileA = a.File;
            var fileB = b.File;
            var sameFile = CompositeLayout.NativeFileEquals(
                folderA: a.Folder,
                pathA: a.Path,
                fileA: in fileA,
                folderB: b.Folder,
                pathB: b.Path,
                fileB: in fileB);
            GC.KeepAlive(_page);
            GC.KeepAlive(other._page);
            return sameFile;
        }
        if (!PropertyCodec.IsSupportedLeafType(typeof(T)))
        {
            var locA = RequireAlive();
            var locB = other.RequireAlive();
            var rowA = new RowLocation(locA.Page, locA.Row);
            var rowB = new RowLocation(locB.Page, locB.Row);
            var leafCount = CompositeLayout.GetLeafCount(typeof(T));
            var sameLeaves = CompositeLayout.LeavesEqual(
                locA: rowA,
                startA: locA.Property,
                locB: rowB,
                startB: locB.Property,
                count: leafCount,
                requireSameKind: false);
            if (sameLeaves)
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
            GC.KeepAlive(_page);
            return hc.ToHashCode();
        }
        if (typeof(T) == typeof(byte[]))
        {
            var hc = new HashCode();
            hc.AddBytes(GetBytesSpan());
            GC.KeepAlive(_page);
            return hc.ToHashCode();
        }
        if (typeof(T) == typeof(FileContent))
        {
            var a = GetNativeFile();
            var file = a.File;
            var hc = new HashCode();
            CompositeLayout.AddNativeFileHash(ref hc, folder: a.Folder, path: a.Path, file: in file);
            GC.KeepAlive(_page);
            return hc.ToHashCode();
        }
        if (!PropertyCodec.IsSupportedLeafType(typeof(T)))
        {
            var loc = RequireAlive();
            var leafCount = CompositeLayout.GetLeafCount(typeof(T));
            return CompositeLayout.HashLeaves(
                loc: new RowLocation(loc.Page, loc.Row),
                start: loc.Property,
                count: leafCount);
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
            GC.KeepAlive(_page);
            if (status == OperationStatus.Done)
            {
                return true;
            }
            return false;
        }
        if (typeof(T) == typeof(byte[]))
        {
            var bytes = GetBytesSpan();
            var ok = Convert.TryToHexStringLower(bytes, d, out w);
            GC.KeepAlive(_page);
            return ok;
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
            var ok = utf8.TryCopyTo(d);
            w = ok ? utf8.Length : 0;
            GC.KeepAlive(_page);
            return ok;
        }
        if (typeof(T) == typeof(byte[]))
        {
            var bytes = GetBytesSpan();
            var ok = Convert.TryToHexStringLower(bytes, d, out w);
            GC.KeepAlive(_page);
            return ok;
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
        var prop = property.RequireFor(loc.Page.KindSchema);
        var data = loc.Page.CheckAlive();
        var value = PropertyCodec.ReadValue<T>(
            data,
            row: loc.Row,
            property: prop.NativeId,
            loc.Page.KindSchema.OwnerSchema);
        GC.KeepAlive(loc.Page);
        return value;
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
        GC.KeepAlive(loc.Page);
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
        var value = PropertyCodec.ReadOptionalStruct<T>(
            data,
            row: loc.Row,
            property: prop.NativeId,
            loc.Page.KindSchema.OwnerSchema);
        GC.KeepAlive(loc.Page);
        return value;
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
        GC.KeepAlive(loc.Page);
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
        GC.KeepAlive(loc.Page);
        sb.Append(" }");
        return sb.ToString();
    }

    /// <inheritdoc />
    public bool Equals(Accessor other)
    {
        var locA = RequireAlive();
        var locB = other.RequireAlive();
        return CompositeLayout.LeavesEqual(
            locA: locA,
            startA: 0,
            locB: locB,
            startB: 0,
            count: locA.Page.KindSchema.Properties.Count,
            requireSameKind: true);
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
        return CompositeLayout.HashLeaves(
            loc,
            start: 0,
            count: loc.Page.KindSchema.Properties.Count,
            kindName: loc.Page.KindSchema.Name);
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
                InputFolder? folder = native.Folder.Length == 0
                    ? null
                    : loc.Page.KindSchema.OwnerSchema.GetInputFolder(native.Folder.ToString());
                GC.KeepAlive(loc.Page);
                return folder;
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
                var native = file.GetNativeFile();
                var nativeFile = native.File;
                var hash = new Hash<byte[]>(in nativeFile.Hash);
                file.KeepAlive();
                return hash;
            }
        }
    }
}

internal static class CompositeLayout
{
    private const int MaxNestingDepth = 32;
    private static readonly ConcurrentDictionary<Type, int> LeafCounts = new();

    internal static int GetLeafCount(Type type)
    {
        return LeafCounts.GetOrAdd(
            type,
            static t =>
            {
                var ancestors = new HashSet<Type>();
                return CountLeaves(t, ancestors, depth: 0);
            });
    }

    internal static bool LeavesEqual(
        RowLocation locA,
        uint startA,
        RowLocation locB,
        uint startB,
        int count,
        bool requireSameKind)
    {
        var kindA = locA.Page.KindSchema;
        var kindB = locB.Page.KindSchema;
        if (requireSameKind && !ReferenceEquals(objA: kindA, objB: kindB))
        {
            return false;
        }
        if ((long) startA + count > kindA.Properties.Count)
        {
            var message = $"Property range [{startA}..{(long) startA + count}) is out of range for kind '{kindA.Name}'.";
            throw new EngineBugException(message);
        }
        if ((long) startB + count > kindB.Properties.Count)
        {
            var message = $"Property range [{startB}..{(long) startB + count}) is out of range for kind '{kindB.Name}'.";
            throw new EngineBugException(message);
        }
        var dataA = locA.Page.CheckAlive();
        var dataB = locB.Page.CheckAlive();
        var schemaA = kindA.OwnerSchema;
        var schemaB = kindB.OwnerSchema;
        var equal = true;
        for (var i = 0; i < count; i++)
        {
            var propA = kindA.Properties[(int) startA + i];
            var propB = kindB.Properties[(int) startB + i];
            if (!requireSameKind
                && (propA.Descriptor != propB.Descriptor || propA.ClrType != propB.ClrType))
            {
                equal = false;
                break;
            }
            if (!PropertyEquals(
                    dataA: dataA,
                    rowA: locA.Row,
                    schemaA: schemaA,
                    propA: propA,
                    dataB: dataB,
                    rowB: locB.Row,
                    schemaB: schemaB,
                    propB: propB))
            {
                equal = false;
                break;
            }
        }
        GC.KeepAlive(locA.Page);
        GC.KeepAlive(locB.Page);
        return equal;
    }

    internal static int HashLeaves(RowLocation loc, uint start, int count, string? kindName = null)
    {
        var kind = loc.Page.KindSchema;
        if ((long) start + count > kind.Properties.Count)
        {
            var message = $"Property range [{start}..{(long) start + count}) is out of range for kind '{kind.Name}'.";
            throw new EngineBugException(message);
        }
        var data = loc.Page.CheckAlive();
        var schema = kind.OwnerSchema;
        var hc = new HashCode();
        if (kindName is not null)
        {
            hc.Add(kindName, StringComparer.Ordinal);
        }
        for (var i = 0; i < count; i++)
        {
            var prop = kind.Properties[(int) start + i];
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
            if (prop.Descriptor.Keep == FactsKeep.Value
                && prop.Descriptor.Type is FactsType.Text or FactsType.Bytes)
            {
                var code = NativeMethods.GetText(
                    data,
                    rowSet: 0,
                    property: prop.NativeId,
                    row: loc.Row,
                    value: out var text,
                    present: out _);
                NativeCall.ThrowIfErrorCode(code);
                hc.AddBytes(text.AsSpan());
            }
            else if (prop.Descriptor.Keep == FactsKeep.Value && prop.Descriptor.Type == FactsType.File)
            {
                var code = NativeMethods.GetFile(
                    data,
                    rowSet: 0,
                    property: prop.NativeId,
                    row: loc.Row,
                    folder: out var folder,
                    path: out var path,
                    fullPath: out _,
                    file: out var file,
                    present: out _);
                NativeCall.ThrowIfErrorCode(code);
                AddNativeFileHash(ref hc, folder: folder, path: path, file: in file);
            }
            else
            {
                var val = PropertyCodec.ReadValueBoxed(
                    data,
                    row: loc.Row,
                    property: prop.NativeId,
                    prop.ClrType,
                    schema);
                hc.Add(val);
            }
        }
        GC.KeepAlive(loc.Page);
        return hc.ToHashCode();
    }

    internal static bool NativeFileEquals(
        NativeText folderA,
        NativeText pathA,
        in NativeFile fileA,
        NativeText folderB,
        NativeText pathB,
        in NativeFile fileB)
    {
        if (!folderA.AsSpan().SequenceEqual(folderB.AsSpan()))
        {
            return false;
        }
        if (!pathA.AsSpan().SequenceEqual(pathB.AsSpan()))
        {
            return false;
        }
        if (fileA.Size != fileB.Size)
        {
            return false;
        }
        if (fileA.ModifiedAt.Ticks != fileB.ModifiedAt.Ticks)
        {
            return false;
        }
        ReadOnlySpan<byte> hashA = fileA.Hash.Bytes;
        ReadOnlySpan<byte> hashB = fileB.Hash.Bytes;
        if (hashA.SequenceEqual(hashB))
        {
            return true;
        }
        return false;
    }

    internal static void AddNativeFileHash(
        ref HashCode hc,
        NativeText folder,
        NativeText path,
        in NativeFile file)
    {
        hc.AddBytes(folder.AsSpan());
        hc.AddBytes(path.AsSpan());
        hc.Add(file.Size);
        hc.Add(file.ModifiedAt.Ticks);
        ReadOnlySpan<byte> hash = file.Hash.Bytes;
        hc.AddBytes(hash);
    }

    private static bool PropertyEquals(
        nint dataA,
        uint rowA,
        SchemaModel schemaA,
        PropertySchema propA,
        nint dataB,
        uint rowB,
        SchemaModel schemaB,
        PropertySchema propB)
    {
        var presentA = PropertyCodec.IsPresent(
            dataA,
            row: rowA,
            property: propA.NativeId,
            propA.Descriptor.Type,
            propA.Descriptor.Keep);
        var presentB = PropertyCodec.IsPresent(
            dataB,
            row: rowB,
            property: propB.NativeId,
            propB.Descriptor.Type,
            propB.Descriptor.Keep);
        if (presentA != presentB)
        {
            return false;
        }
        if (!presentA)
        {
            return true;
        }
        if (propA.Descriptor.Keep == FactsKeep.Value
            && propA.Descriptor.Type is FactsType.Text or FactsType.Bytes)
        {
            var codeA = NativeMethods.GetText(
                dataA,
                rowSet: 0,
                property: propA.NativeId,
                row: rowA,
                value: out var textA,
                present: out _);
            NativeCall.ThrowIfErrorCode(codeA);
            var codeB = NativeMethods.GetText(
                dataB,
                rowSet: 0,
                property: propB.NativeId,
                row: rowB,
                value: out var textB,
                present: out _);
            NativeCall.ThrowIfErrorCode(codeB);
            if (textA.AsSpan().SequenceEqual(textB.AsSpan()))
            {
                return true;
            }
            return false;
        }
        if (propA.Descriptor.Keep == FactsKeep.Value && propA.Descriptor.Type == FactsType.File)
        {
            var codeA = NativeMethods.GetFile(
                dataA,
                rowSet: 0,
                property: propA.NativeId,
                row: rowA,
                folder: out var folderA,
                path: out var pathA,
                fullPath: out _,
                file: out var fileA,
                present: out _);
            NativeCall.ThrowIfErrorCode(codeA);
            var codeB = NativeMethods.GetFile(
                dataB,
                rowSet: 0,
                property: propB.NativeId,
                row: rowB,
                folder: out var folderB,
                path: out var pathB,
                fullPath: out _,
                file: out var fileB,
                present: out _);
            NativeCall.ThrowIfErrorCode(codeB);
            if (NativeFileEquals(
                    folderA: folderA,
                    pathA: pathA,
                    fileA: in fileA,
                    folderB: folderB,
                    pathB: pathB,
                    fileB: in fileB))
            {
                return true;
            }
            return false;
        }
        var valA = PropertyCodec.ReadValueBoxed(
            dataA,
            row: rowA,
            property: propA.NativeId,
            propA.ClrType,
            schemaA);
        var valB = PropertyCodec.ReadValueBoxed(
            dataB,
            row: rowB,
            property: propB.NativeId,
            propB.ClrType,
            schemaB);
        if (Equals(objA: valA, objB: valB))
        {
            return true;
        }
        return false;
    }

    private static int CountLeaves(Type type, HashSet<Type> ancestors, int depth)
    {
        if (!ancestors.Add(type))
        {
            var message = $"Type '{type.FullName}' is recursive and cannot be flattened.";
            throw new ArgumentException(message);
        }
        try
        {
            if (depth > MaxNestingDepth)
            {
                var message = $"Type '{type.FullName}' exceeds maximum nesting depth ({MaxNestingDepth}).";
                throw new ArgumentException(message);
            }
            var members = TypeMemberLayout.Collect(type);
            _ = TypeMemberLayout.SelectConstructor(type, members, out var ctorMembers);
            var usedMembers = new HashSet<string>(StringComparer.Ordinal);
            var count = 0;

            foreach (var binding in ctorMembers)
            {
                if (!usedMembers.Add(binding.Member.Name))
                {
                    continue;
                }
                count += CountPropertyLeaves(binding.Member.Type, ancestors, depth);
            }

            foreach (var member in members.Values)
            {
                if (usedMembers.Contains(member.Name) || !member.IsSettable)
                {
                    continue;
                }
                count += CountPropertyLeaves(member.Type, ancestors, depth);
            }

            return count;
        }
        finally
        {
            ancestors.Remove(type);
        }
    }

    private static int CountPropertyLeaves(Type propertyType, HashSet<Type> ancestors, int depth)
    {
        var nonNull = Nullable.GetUnderlyingType(propertyType) ?? propertyType;
        if (PropertyCodec.IsSupportedLeafType(nonNull))
        {
            return 1;
        }
        return CountLeaves(nonNull, ancestors, depth + 1);
    }
}

internal readonly record struct AccessibleMember(
    string Name,
    Type Type,
    bool IsSettable,
    PropertyInfo? Property,
    FieldInfo? Field)
{
    internal object? GetValue(object instance) =>
        Property is not null ? Property.GetValue(instance) : Field!.GetValue(instance);

    internal void SetValue(object instance, object? value)
    {
        if (Property is not null)
        {
            Property.SetValue(obj: instance, value: value);
        }
        else
        {
            Field!.SetValue(obj: instance, value: value);
        }
    }

    internal bool IsNullableReference(NullabilityInfoContext nullability)
    {
        if (Type.IsValueType)
        {
            return false;
        }
        var info = Property is not null
            ? nullability.Create(Property)
            : nullability.Create(Field!);
        if (info.ReadState == NullabilityState.Nullable)
        {
            return true;
        }
        return false;
    }
}

internal readonly record struct ConstructorMemberBinding(
    ParameterInfo Parameter,
    AccessibleMember Member);

internal static class TypeMemberLayout
{
    internal static Dictionary<string, AccessibleMember> Collect(Type type)
    {
        var chain = new List<Type>();
        for (var current = type;
             current is not null && current != typeof(object) && current != typeof(ValueType);
             current = current.BaseType)
        {
            chain.Add(current);
        }
        chain.Reverse();

        var isRecord = IsRecordClass(type);
        var members = new Dictionary<string, AccessibleMember>(StringComparer.Ordinal);
        const BindingFlags flags = BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance | BindingFlags.DeclaredOnly;
        foreach (var current in chain)
        {
            foreach (var prop in current.GetProperties(flags))
            {
                if (!prop.CanRead || prop.GetIndexParameters().Length > 0)
                {
                    continue;
                }
                var getter = prop.GetGetMethod(nonPublic: true);
                if (getter is null || !IsPublicOrInternal(getter))
                {
                    continue;
                }
                if (isRecord && prop.Name == "EqualityContract")
                {
                    continue;
                }
                if (getter.GetBaseDefinition() != getter && members.ContainsKey(prop.Name))
                {
                    continue;
                }
                var setter = prop.GetSetMethod(nonPublic: true);
                var isSettable = setter is not null && IsPublicOrInternal(setter);
                members[prop.Name] = new AccessibleMember(
                    prop.Name,
                    prop.PropertyType,
                    isSettable,
                    Property: prop,
                    Field: null);
            }

            foreach (var field in current.GetFields(flags))
            {
                if (!IsPublicOrInternal(field) || field.IsSpecialName)
                {
                    continue;
                }
                if (field.Name.StartsWith('<'))
                {
                    continue;
                }
                if (field.IsDefined(typeof(CompilerGeneratedAttribute), inherit: false))
                {
                    continue;
                }
                members[field.Name] = new AccessibleMember(
                    field.Name,
                    field.FieldType,
                    IsSettable: !field.IsInitOnly,
                    Property: null,
                    Field: field);
            }
        }

        return members;
    }

    internal static ConstructorInfo? SelectConstructor(
        Type type,
        Dictionary<string, AccessibleMember> members,
        out ConstructorMemberBinding[] bindings)
    {
        var isRecord = IsRecordClass(type);
        var ctors = type
            .GetConstructors(BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance)
            .Where(IsConstructorAccessible)
            .OrderByDescending(static c => c.GetParameters().Length)
            .ToArray();

        ConstructorInfo? parameterless = null;
        foreach (var ctor in ctors)
        {
            var parameters = ctor.GetParameters();
            if (parameters.Length == 0)
            {
                parameterless = ctor;
                continue;
            }
            if (isRecord && parameters.Length == 1)
            {
                if (parameters[0].ParameterType == type)
                {
                    continue;
                }
            }
            var candidateBindings = new ConstructorMemberBinding[parameters.Length];
            var allMatch = true;
            for (var i = 0; i < parameters.Length; i++)
            {
                if (!TryMatchMember(parameters[i], members, out var matched))
                {
                    allMatch = false;
                    break;
                }
                candidateBindings[i] = new ConstructorMemberBinding(parameters[i], matched);
            }
            if (allMatch)
            {
                bindings = candidateBindings;
                return ctor;
            }
        }

        bindings = [];
        return parameterless;
    }

    private static bool TryMatchMember(
        ParameterInfo parameter,
        Dictionary<string, AccessibleMember> members,
        out AccessibleMember matched)
    {
        matched = default;
        if (parameter.Name is null || parameter.IsOut)
        {
            return false;
        }
        if (parameter.ParameterType.IsByRef && !parameter.IsIn)
        {
            return false;
        }
        var paramType = parameter.ParameterType.IsByRef
            ? parameter.ParameterType.GetElementType()!
            : parameter.ParameterType;

        if (members.TryGetValue(parameter.Name, out var exact))
        {
            if (exact.Type == paramType)
            {
                matched = exact;
                return true;
            }
        }

        AccessibleMember? caseInsensitiveMatch = null;
        foreach (var candidate in members.Values)
        {
            if (!string.Equals(candidate.Name, parameter.Name, StringComparison.OrdinalIgnoreCase))
            {
                continue;
            }
            if (candidate.Type != paramType)
            {
                continue;
            }
            if (caseInsensitiveMatch is not null)
            {
                return false;
            }
            caseInsensitiveMatch = candidate;
        }

        if (caseInsensitiveMatch is { } unique)
        {
            matched = unique;
            return true;
        }
        return false;
    }

    private static bool IsRecordClass(Type type)
    {
        if (type.IsValueType)
        {
            return false;
        }
        var eqContract = type.GetProperty(
            name: "EqualityContract",
            bindingAttr: BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance,
            binder: null,
            returnType: typeof(Type),
            types: Type.EmptyTypes,
            modifiers: null);
        if (eqContract is null)
        {
            return false;
        }
        var cloneMethod = type.GetMethod(
            name: "<Clone>$",
            bindingAttr: BindingFlags.Public | BindingFlags.Instance,
            binder: null,
            types: Type.EmptyTypes,
            modifiers: null);
        if (cloneMethod is not null)
        {
            return true;
        }
        return false;
    }

    private static bool IsConstructorAccessible(MethodBase method) =>
        method.IsPublic || method.IsAssembly || method.IsFamilyOrAssembly;

    private static bool IsPublicOrInternal(MethodBase method) =>
        method.IsPublic || method.IsAssembly;

    private static bool IsPublicOrInternal(FieldInfo field) =>
        field.IsPublic || field.IsAssembly;
}
