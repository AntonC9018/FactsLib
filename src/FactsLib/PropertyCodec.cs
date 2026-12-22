using System.Collections.Concurrent;
using FactsLib.Native;

namespace FactsLib;

internal readonly record struct PropertyDescriptor(FactsType Type, FactsKeep Keep);

/// <summary>Knows how one CLR type is stored as a property. There is one per supported leaf type.</summary>
internal abstract class PropertyCodec
{
    private const long UnixEpochTicks = 621_355_968_000_000_000L; // DateTimeOffset.UnixEpoch.Ticks

    private static readonly ConcurrentDictionary<Type, PropertyCodec?> Codecs = new(
        new Dictionary<Type, PropertyCodec?>
        {
            [typeof(int)] = new Int32Codec(),
            [typeof(long)] = new Int64Codec(),
            [typeof(bool)] = new BooleanCodec(),
            [typeof(DateOnly)] = new DateOnlyCodec(),
            [typeof(DateTimeOffset)] = new TimestampCodec(),
            [typeof(string)] = new StringCodec(),
            [typeof(byte[])] = new BytesCodec(),
            [typeof(Guid)] = new GuidCodec(),
            [typeof(FileContent)] = new FileCodec(),
            [typeof(Hash<string>)] = new HashCodec<string>(FactsType.Text),
            [typeof(Hash<byte[]>)] = new HashCodec<byte[]>(FactsType.Bytes),
            [typeof(Fingerprint<string>)] = new FingerprintCodec<string>(FactsType.Text),
            [typeof(Fingerprint<byte[]>)] = new FingerprintCodec<byte[]>(FactsType.Bytes),
        });

    private protected PropertyCodec(PropertyDescriptor descriptor)
    {
        Descriptor = descriptor;
    }

    internal PropertyDescriptor Descriptor { get; }

    /// <summary>Finds the codec of a type or of its nullable form, or <c>null</c> if it is not a leaf type.</summary>
    internal static PropertyCodec? Find(Type type)
    {
        var nonNull = Nullable.GetUnderlyingType(type) ?? type;
        return Codecs.GetOrAdd(nonNull, CreateEnumCodec);
    }

    private static PropertyCodec? CreateEnumCodec(Type type)
    {
        if (!type.IsEnum)
        {
            return null;
        }
        var codecType = typeof(EnumCodec<>).MakeGenericType(type);
        return (PropertyCodec) Activator.CreateInstance(codecType)!;
    }

    private static PropertyCodec GetForBoxed(object value)
    {
        var type = value.GetType();
        if (Find(type) is { } codec)
        {
            return codec;
        }
        var message = $"Unsupported property value type '{type.FullName}'.";
        throw new ArgumentException(message);
    }

    /// <summary>Copies a value whose static type may be nullable or <see cref="object" />.</summary>
    internal static FactValue ToFactValue<T>(T value)
    {
        if (value is null)
        {
            return FactValue.Missing;
        }
        if (PropertyCodec<T>.Instance is { } codec)
        {
            return codec.ToFactValue(value);
        }
        return GetForBoxed(value)
            .ToFactValueBoxed(value);
    }

    /// <summary>Writes a value whose static type may be nullable or <see cref="object" />.</summary>
    internal static void Write<T>(PropertySink sink, T value)
    {
        if (value is null)
        {
            return;
        }
        if (PropertyCodec<T>.Instance is { } codec)
        {
            codec.Write(sink, value);
            return;
        }
        GetForBoxed(value)
            .ToFactValueBoxed(value)
            .WriteTo(sink);
    }

    internal static long ToUnixTicks(DateTimeOffset value) => value.UtcTicks - UnixEpochTicks;

    internal static DateTimeOffset FromUnixTicks(long ticks)
    {
        const long minUnixTicks = -UnixEpochTicks;
        var maxUnixTicks = DateTimeOffset.MaxValue.Ticks - UnixEpochTicks;
        if (ticks < minUnixTicks || ticks > maxUnixTicks)
        {
            throw new ValueDoesNotFitException("Timestamp value is out of range for DateTimeOffset.");
        }
        return new DateTimeOffset(ticks + UnixEpochTicks, TimeSpan.Zero);
    }

    internal abstract bool IsPresent(in PropertyCell cell);

    /// <summary>Reads a boxed value, or <c>null</c> if it is missing.</summary>
    internal abstract object? ReadBoxed(in PropertyCell cell);

    internal abstract FactValue ToFactValueBoxed(object value);

    /// <summary>Compares two cells of this type by presence and value.</summary>
    internal abstract bool CellsEqual(in PropertyCell left, in PropertyCell right);

    /// <summary>Hashes a cell so that equal cells have equal hashes.</summary>
    internal abstract void AddCellHash(ref HashCode hash, in PropertyCell cell);
}

internal abstract class PropertyCodec<T> : PropertyCodec
{
    // Enums are created here because finding them by type needs reflection.
    /// <summary>The codec of <typeparamref name="T" />, or <c>null</c> if it is not a leaf type.</summary>
    internal static readonly PropertyCodec<T>? Instance =
        typeof(T).IsEnum ? new EnumCodec<T>() : Find(typeof(T)) as PropertyCodec<T>;

    private protected PropertyCodec(FactsType type, FactsKeep keep = FactsKeep.Value)
        : base(new PropertyDescriptor(type, keep))
    {
    }

    internal static PropertyCodec<T> Required
    {
        get
        {
            if (Instance is null)
            {
                var message = $"Unsupported property type '{typeof(T).FullName}'.";
                throw new ArgumentException(message);
            }
            return Instance;
        }
    }

    /// <summary>Reads presence and value together. The value is the default if it is missing.</summary>
    internal abstract T? Read(in PropertyCell cell, out bool present);

    internal abstract FactValue ToFactValue(T value);

    /// <summary>Overridden where <see cref="ToFactValue(T)" /> would copy the value first.</summary>
    internal virtual void Write(PropertySink sink, T value)
    {
        ToFactValue(value)
            .WriteTo(sink);
    }

    /// <summary>Copies the value of a present cell.</summary>
    internal virtual FactValue CopyCell(in PropertyCell cell)
    {
        var value = ReadRequired(in cell);
        return ToFactValue(value);
    }

    /// <summary>Writes the value of a present cell.</summary>
    internal virtual void WriteCell(PropertySink sink, in PropertyCell cell)
    {
        var value = ReadRequired(in cell);
        Write(sink, value);
    }

    internal T ReadRequired(in PropertyCell cell)
    {
        var value = Read(in cell, out var present);
        cell.RequirePresent(present);
        return value!;
    }

    internal sealed override object? ReadBoxed(in PropertyCell cell)
    {
        var value = Read(in cell, out var present);
        if (!present)
        {
            return null;
        }
        return value;
    }

    internal sealed override FactValue ToFactValueBoxed(object value) => ToFactValue((T) value);
}

/// <summary>A codec that reads cells in the native form <typeparamref name="TRaw" />.</summary>
internal abstract class PropertyCodec<T, TRaw> : PropertyCodec<T>
{
    private protected PropertyCodec(FactsType type, FactsKeep keep = FactsKeep.Value)
        : base(type, keep)
    {
    }

    internal sealed override bool IsPresent(in PropertyCell cell) => TryReadRaw(in cell, out _);

    internal sealed override T? Read(in PropertyCell cell, out bool present)
    {
        present = TryReadRaw(in cell, out var raw);
        if (!present)
        {
            return default;
        }
        return FromRaw(in raw, cell.Schema);
    }

    internal sealed override bool CellsEqual(in PropertyCell left, in PropertyCell right)
    {
        var leftPresent = TryReadRaw(in left, out var leftRaw);
        var rightPresent = TryReadRaw(in right, out var rightRaw);
        if (leftPresent != rightPresent)
        {
            return false;
        }
        if (!leftPresent)
        {
            return true;
        }
        var sameValue = RawEquals(left: in leftRaw, right: in rightRaw);
        return sameValue;
    }

    internal sealed override void AddCellHash(ref HashCode hash, in PropertyCell cell)
    {
        var present = TryReadRaw(in cell, out var raw);
        hash.Add(present);
        if (present)
        {
            AddRawHash(ref hash, in raw);
        }
    }

    private protected abstract bool TryReadRaw(in PropertyCell cell, out TRaw raw);
    private protected abstract T FromRaw(in TRaw raw, SchemaModel schema);
    private protected abstract bool RawEquals(in TRaw left, in TRaw right);
    private protected abstract void AddRawHash(ref HashCode hash, in TRaw raw);
}
