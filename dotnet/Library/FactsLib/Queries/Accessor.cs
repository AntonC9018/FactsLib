using System.Buffers;
using System.Globalization;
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

/// <summary>A row in a page of native memory.</summary>
internal readonly record struct RowLocation(DataPage Page, uint Row)
{
    internal KindSchema Kind => Page.KindSchema;

    /// <summary>Returns the whole row as a fact.</summary>
    internal Accessor<TFact> ToFact<TFact>() where TFact : notnull =>
        new(Page, row: Row, property: default, AccessorKind.Fact);

    /// <inheritdoc cref="ToFact{TFact}" />
    internal Accessor ToFact() => new(Page, Row);

    /// <summary>Puts the key after a name, such as <c>title(ivanov.pdf)</c>.</summary>
    internal string FormatWithKey(string name)
    {
        var text = new StringBuilder(name);
        text.Append('(');
        var separator = string.Empty;
        foreach (var property in Kind.KeyProperties)
        {
            text.Append(separator)
                .Append(Format(property));
            separator = ", ";
        }
        text.Append(')');
        return text.ToString();
    }

    internal PropertyCell GetCell(NativePropertyId property, bool isFilePath = false) =>
        new(Page, row: Row, property: property, isFilePath);

    internal T Read<T>(NativePropertyId property, bool isFilePath = false) where T : notnull
    {
        var codec = PropertyCodec<T>.Required;
        using var cell = GetCell(property, isFilePath);
        var value = codec.ReadRequired(in cell);
        return value;
    }

    internal T? ReadOptionalStruct<T>(NativePropertyId property) where T : struct
    {
        var codec = PropertyCodec<T>.Required;
        using var cell = GetCell(property);
        var value = codec.Read(in cell, out var present);
        if (!present)
        {
            return null;
        }
        return value;
    }

    internal T? ReadOptionalClass<T>(NativePropertyId property) where T : class
    {
        var codec = PropertyCodec<T>.Required;
        using var cell = GetCell(property);
        var value = codec.Read(in cell, out _);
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
        using var cell = GetCell(property.NativeId);
        var value = codec.ReadBoxed(in cell);
        if (!property.IsOptional)
        {
            cell.RequirePresent(value is not null);
        }
        return value;
    }

    /// <summary>Formats the value of a property, or returns <c>null</c> if it is missing.</summary>
    internal string? Format(PropertySchema property)
    {
        return ReadBoxed(property, property.Codec) switch
        {
            byte[] bytes => Convert.ToHexStringLower(bytes),
            { } value => Convert.ToString(value, CultureInfo.InvariantCulture),
            null => null,
        };
    }

    internal bool IsPresent(PropertySchema property)
    {
        using var cell = GetCell(property.NativeId);
        var present = property.Codec.IsPresent(in cell);
        return present;
    }
}

/// <summary>Reads a fact or property value in place. It works until the engine is disposed, or for a chunk input, until the chunk ends.</summary>
public readonly struct Accessor<T> : IEquatable<Accessor<T>>, ISpanFormattable, IUtf8SpanFormattable
    where T : notnull
{
    private readonly DataPage? _page;
    private readonly uint _row;
    private readonly NativePropertyId _property;
    private readonly AccessorKind _kind;

    internal Accessor(DataPage page, uint row, NativePropertyId property, AccessorKind kind)
    {
        _page = page;
        _row = row;
        _property = property;
        _kind = kind;
    }

    internal RowLocation RequireAlive()
    {
        if (_page is null)
        {
            throw new ObjectDisposedException(nameof(Accessor<T>), "Accessor is not initialized.");
        }
        _page.CheckAlive();
        return new RowLocation(_page, Row: _row);
    }

    internal PropertyCell GetCell()
    {
        var loc = RequireAlive();
        return loc.GetCell(_property, isFilePath: _kind == AccessorKind.FilePath);
    }

    /// <summary>The text or bytes in native memory. Nothing keeps them alive after the call.</summary>
    internal ReadOnlySpan<byte> GetSpan()
    {
        using var cell = GetCell();
        return cell.GetText()
            .AsSpan();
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
        using var cell = GetCell();
        var value = codec.CopyCell(in cell);
        return value;
    }

    internal void WriteTo(PropertySink sink)
    {
        var codec = PropertyCodec<T>.Required;
        using var cell = GetCell();
        codec.WriteCell(sink, in cell);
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

    /// <summary>Reads a member of the fact, which is a property or an object made of several.</summary>
    /// <param name="path">The name of the member, such as "Page" or "Page.Pdf".</param>
    /// <param name="position">The position of its first property.</param>
    internal TValue ReadMember<TValue>(string path, int position) where TValue : notnull
    {
        if (PropertyCodec<TValue>.Instance is null)
        {
            var loc = RequireAlive();
            if (loc.Kind.HasByHandReader)
            {
                return (TValue) loc.Kind.ReadNestedByHand(loc, path);
            }
        }
        return ReadAccessorAt<TValue>(position)
            .GetValue();
    }

    private NativePropertyId GetPropertyAt(int position) => new(checked(_property.Number + (uint) position));

    /// <inheritdoc />
    public override string ToString()
    {
        if (typeof(T) == typeof(byte[]))
        {
            using var cell = GetCell();
            return Convert.ToHexStringLower(cell.GetText().AsSpan());
        }
        return Format();
    }

    /// <summary>Whether this is a fact of which only the key can be read.</summary>
    private bool IsOnlyKey() => _kind == AccessorKind.Fact && RequireAlive().Page.HasOnlyKeys;

    /// <summary>Formats the value, or what is known of the fact if that is only its key.</summary>
    private string Format(string? format = null, IFormatProvider? provider = null)
    {
        if (IsOnlyKey())
        {
            return RequireAlive()
                .ToFact()
                .ToString();
        }
        var value = GetValue();
        if (value is IFormattable formattable)
        {
            return formattable.ToString(format, provider);
        }
        var text = value.ToString() ?? string.Empty;
        return text;
    }

    /// <summary>
    /// Returns the value as an interface that writes it without making a string. That is worth it only for a struct.
    /// </summary>
    private bool TryGetValueAs<TFormattable>(out TFormattable value) where TFormattable : class
    {
        value = null!;
        if (default(T) is not TFormattable || IsOnlyKey())
        {
            return false;
        }
        value = (TFormattable) (object) GetValue();
        return true;
    }

    /// <inheritdoc />
    public bool Equals(Accessor<T> other)
    {
        if (PropertyCodec<T>.Instance is { } codec)
        {
            using var left = GetCell();
            using var right = other.GetCell();
            var equal = codec.CellsEqual(left: in left, right: in right);
            return equal;
        }
        var locA = RequireAlive();
        var locB = other.RequireAlive();
        var leavesA = GetCompositeLeaves(locA);
        var leavesB = other.GetCompositeLeaves(locB);
        var checkNames = _kind == AccessorKind.Fact
            && other._kind == AccessorKind.Fact
            && !ReferenceEquals(objA: locA.Kind, objB: locB.Kind);
        var sameLeaves = CompositeLayout.LeavesEqual(
            locA: locA,
            leavesA: leavesA,
            locB: locB,
            leavesB: leavesB,
            checkNames: checkNames);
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
            using var cell = GetCell();
            codec.AddCellHash(ref hash, in cell);
            return hash.ToHashCode();
        }
        var loc = RequireAlive();
        var leaves = GetCompositeLeaves(loc);
        CompositeLayout.AddLeafHashes(ref hash, loc, leaves);
        return hash.ToHashCode();
    }

    private ReadOnlySpan<PropertySchema> GetCompositeLeaves(RowLocation loc)
    {
        if (_kind == AccessorKind.Fact)
        {
            return loc.Page.Properties;
        }
        var leafCount = CompositeLayout.GetLeafCount(typeof(T));
        return loc.Kind.GetPropertyRange(_property, leafCount);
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
        return Format(format, provider);
    }

    bool ISpanFormattable.TryFormat(Span<char> d, out int w, ReadOnlySpan<char> f, IFormatProvider? p)
    {
        if (typeof(T) == typeof(string))
        {
            using var cell = GetCell();
            var utf8 = cell.GetText().AsSpan();
            var status = Utf8.ToUtf16(
                source: utf8,
                destination: d,
                bytesRead: out _,
                charsWritten: out w,
                replaceInvalidSequences: false);
            var decoded = status == OperationStatus.Done;
            return decoded;
        }
        if (typeof(T) == typeof(byte[]))
        {
            using var cell = GetCell();
            var bytes = cell.GetText().AsSpan();
            var ok = Convert.TryToHexStringLower(bytes, d, out w);
            return ok;
        }
        if (TryGetValueAs<ISpanFormattable>(out var sf))
        {
            var formatted = sf.TryFormat(d, out w, f, p);
            return formatted;
        }
        var s = Format(f.IsEmpty ? null : f.ToString(), p);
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
            using var cell = GetCell();
            var utf8 = cell.GetText().AsSpan();
            var ok = utf8.TryCopyTo(d);
            w = ok ? utf8.Length : 0;
            return ok;
        }
        if (typeof(T) == typeof(byte[]))
        {
            using var cell = GetCell();
            var bytes = cell.GetText().AsSpan();
            var ok = Convert.TryToHexStringLower(bytes, d, out w);
            return ok;
        }
        if (TryGetValueAs<IUtf8SpanFormattable>(out var uf))
        {
            var formatted = uf.TryFormat(d, out w, f, p);
            return formatted;
        }
        var s = Format(f.IsEmpty ? null : f.ToString(), p);
        var status = Utf8.FromUtf16(
            source: s.AsSpan(),
            destination: d,
            charsRead: out _,
            bytesWritten: out w,
            replaceInvalidSequences: false);
        if (status == OperationStatus.InvalidData)
        {
            throw new ArgumentException("Formatted text contains invalid UTF-16 surrogate characters.");
        }
        var encoded = status == OperationStatus.Done;
        return encoded;
    }
}

/// <summary>Reads a fact of an untyped kind in place. It works until the engine is disposed, or for a chunk input, until the chunk ends.</summary>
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
            _page.CheckAlive();
            return new FactKind(_page.KindSchema);
        }
    }

    internal RowLocation RequireAlive()
    {
        if (_page is null)
        {
            throw new ObjectDisposedException(nameof(Accessor), "Accessor is not initialized.");
        }
        _page.CheckAlive();
        return new RowLocation(_page, Row: _row);
    }

    /// <summary>Returns the same fact with its class.</summary>
    /// <exception cref="InvalidCastException">The fact is of another kind.</exception>
    public Accessor<TFact> As<TFact>() where TFact : notnull
    {
        if (!TryAs<TFact>(out var fact))
        {
            var message = $"A fact of '{Kind.Name}' cannot be read as '{typeof(TFact).FullName}'.";
            throw new InvalidCastException(message);
        }
        return fact;
    }

    /// <summary>Returns the same fact with its class, unless it is of another kind.</summary>
    public bool TryAs<TFact>(out Accessor<TFact> fact) where TFact : notnull
    {
        var loc = RequireAlive();
        if (loc.Kind.ClrType != typeof(TFact))
        {
            fact = default;
            return false;
        }
        fact = loc.ToFact<TFact>();
        return true;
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
        foreach (var property in loc.Page.Properties)
        {
            sb.Append(separator)
                .Append(property.Name)
                .Append(" = ")
                .Append(loc.Format(property) ?? "null");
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
            leavesA: locA.Page.Properties,
            locB: locB,
            leavesB: locB.Page.Properties);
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
        CompositeLayout.AddLeafHashes(ref hash, loc, loc.Page.Properties);
        return hash.ToHashCode();
    }

    /// <summary>Compares two accessors by content.</summary>
    public static bool operator ==(Accessor left, Accessor right) => left.Equals(right);

    /// <summary>Compares two accessors for inequality by content.</summary>
    public static bool operator !=(Accessor left, Accessor right) => !left.Equals(right);
}
