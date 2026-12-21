using System.Diagnostics;
using System.Runtime.CompilerServices;
using System.Text;
using FactsLib.Native;

namespace FactsLib;

internal abstract class IntegerCodec<T> : PropertyCodec<T, long>
{
    private protected IntegerCodec(FactsType type = FactsType.Integer)
        : base(type)
    {
    }

    internal sealed override FactValue ToFactValue(T value)
    {
        var raw = ToInteger(value);
        return FactValue.FromInteger(raw);
    }

    private protected sealed override bool TryReadRaw(in PropertyCell cell, out long raw) => cell.TryGetInteger(out raw);

    private protected sealed override T FromRaw(in long raw, SchemaModel schema) => FromInteger(raw);

    private protected sealed override bool RawEquals(in long left, in long right) => left == right;

    private protected sealed override void AddRawHash(ref HashCode hash, in long raw) => hash.Add(raw);

    private protected abstract T FromInteger(long value);
    private protected abstract long ToInteger(T value);
}

internal sealed class Int32Codec : IntegerCodec<int>
{
    private protected override int FromInteger(long value)
    {
        if (value < int.MinValue || value > int.MaxValue)
        {
            var message = $"Stored integer {value} is out of range for Int32.";
            throw new ValueDoesNotFitException(message);
        }
        return (int) value;
    }

    private protected override long ToInteger(int value) => value;
}

internal sealed class Int64Codec : IntegerCodec<long>
{
    private protected override long FromInteger(long value) => value;
    private protected override long ToInteger(long value) => value;
}

internal sealed class BooleanCodec() : IntegerCodec<bool>(FactsType.Boolean)
{
    private protected override bool FromInteger(long value) => value != 0;
    private protected override long ToInteger(bool value) => value ? 1 : 0;
}

internal sealed class DateOnlyCodec : IntegerCodec<DateOnly>
{
    private protected override DateOnly FromInteger(long value)
    {
        if (value < DateOnly.MinValue.DayNumber || value > DateOnly.MaxValue.DayNumber)
        {
            var message = $"Stored day number {value} is out of range for DateOnly.";
            throw new ValueDoesNotFitException(message);
        }
        return DateOnly.FromDayNumber((int) value);
    }

    private protected override long ToInteger(DateOnly value) => value.DayNumber;
}

/// <summary>Reinterprets the enum <typeparamref name="T" /> as its underlying type, to avoid boxing.</summary>
internal sealed class EnumCodec<T> : IntegerCodec<T>
{
    private static readonly TypeCode Underlying = Type.GetTypeCode(typeof(T));

    private protected override T FromInteger(long value)
    {
        try
        {
            switch (Underlying)
            {
                case TypeCode.SByte:
                    return Reinterpret(checked((sbyte) value));
                case TypeCode.Byte:
                    return Reinterpret(checked((byte) value));
                case TypeCode.Int16:
                    return Reinterpret(checked((short) value));
                case TypeCode.UInt16:
                    return Reinterpret(checked((ushort) value));
                case TypeCode.Int32:
                    return Reinterpret(checked((int) value));
                case TypeCode.UInt32:
                    return Reinterpret(checked((uint) value));
                // An unsigned value above the range of long is stored as a negative one.
                case TypeCode.Int64:
                case TypeCode.UInt64:
                    return Reinterpret(value);
                default:
                    throw UnsupportedUnderlying();
            }
        }
        catch (OverflowException)
        {
            var message = $"Stored value {value} is out of range for enum '{typeof(T).Name}'.";
            throw new ValueDoesNotFitException(message);
        }

        static T Reinterpret<TUnderlying>(TUnderlying raw) => Unsafe.As<TUnderlying, T>(ref raw);
    }

    private protected override long ToInteger(T value)
    {
        return Underlying switch
        {
            TypeCode.SByte => Unsafe.As<T, sbyte>(ref value),
            TypeCode.Byte => Unsafe.As<T, byte>(ref value),
            TypeCode.Int16 => Unsafe.As<T, short>(ref value),
            TypeCode.UInt16 => Unsafe.As<T, ushort>(ref value),
            TypeCode.Int32 => Unsafe.As<T, int>(ref value),
            TypeCode.UInt32 => Unsafe.As<T, uint>(ref value),
            TypeCode.Int64 or TypeCode.UInt64 => Unsafe.As<T, long>(ref value),
            _ => throw UnsupportedUnderlying(),
        };
    }

    private static ArgumentException UnsupportedUnderlying()
    {
        var message = $"Unsupported underlying type of enum '{typeof(T).FullName}'.";
        return new ArgumentException(message);
    }
}

internal sealed class TimestampCodec() : PropertyCodec<DateTimeOffset, NativeTimestamp>(FactsType.Timestamp)
{
    internal override FactValue ToFactValue(DateTimeOffset value)
    {
        var ticks = ToUnixTicks(value);
        return FactValue.FromTimestamp(ticks);
    }

    private protected override bool TryReadRaw(in PropertyCell cell, out NativeTimestamp raw) =>
        cell.TryGetTimestamp(out raw);

    private protected override DateTimeOffset FromRaw(in NativeTimestamp raw, SchemaModel schema) =>
        FromUnixTicks(raw.Ticks);

    private protected override bool RawEquals(in NativeTimestamp left, in NativeTimestamp right) =>
        left.Ticks == right.Ticks;

    private protected override void AddRawHash(ref HashCode hash, in NativeTimestamp raw) => hash.Add(raw.Ticks);
}

/// <summary>For the types stored as text or bytes, which can be compared, hashed and copied in place.</summary>
internal abstract class TextCodec<T> : PropertyCodec<T, NativeText>
{
    private protected TextCodec(FactsType type)
        : base(type)
    {
    }

    internal sealed override FactValue CopyCell(in PropertyCell cell)
    {
        var text = cell.GetText();
        return FactValue.FromBytes(text.AsSpan());
    }

    internal sealed override void WriteCell(PropertySink sink, in PropertyCell cell)
    {
        var text = cell.GetText();
        sink.SetText(text.AsSpan());
    }

    private protected sealed override bool TryReadRaw(in PropertyCell cell, out NativeText raw) =>
        cell.TryGetText(out raw);

    private protected sealed override T FromRaw(in NativeText raw, SchemaModel schema) => FromBytes(raw.AsSpan());

    private protected sealed override bool RawEquals(in NativeText left, in NativeText right) =>
        left.AsSpan().SequenceEqual(right.AsSpan());

    private protected sealed override void AddRawHash(ref HashCode hash, in NativeText raw) =>
        hash.AddBytes(raw.AsSpan());

    private protected abstract T FromBytes(ReadOnlySpan<byte> bytes);
}

internal sealed class StringCodec() : TextCodec<string>(FactsType.Text)
{
    internal override FactValue ToFactValue(string value) => FactValue.FromText(value);

    internal override void Write(PropertySink sink, string value)
    {
        using var utf8 = new Utf8Text(value, stackalloc byte[Utf8Text.ScratchSize]);
        sink.SetText(utf8.Bytes);
    }

    private protected override string FromBytes(ReadOnlySpan<byte> bytes) => Encoding.UTF8.GetString(bytes);
}

internal sealed class BytesCodec() : TextCodec<byte[]>(FactsType.Bytes)
{
    internal override FactValue ToFactValue(byte[] value) => FactValue.FromBytes(value);

    internal override void Write(PropertySink sink, byte[] value) => sink.SetText(value);

    private protected override byte[] FromBytes(ReadOnlySpan<byte> bytes) => bytes.ToArray();
}

internal sealed class GuidCodec() : TextCodec<Guid>(FactsType.Bytes)
{
    private const int GuidSize = 16;

    internal override FactValue ToFactValue(Guid value)
    {
        Span<byte> bytes = stackalloc byte[GuidSize];
        WriteBytes(bytes, value);
        return FactValue.FromBytes(bytes);
    }

    internal override void Write(PropertySink sink, Guid value)
    {
        Span<byte> bytes = stackalloc byte[GuidSize];
        WriteBytes(bytes, value);
        sink.SetText(bytes);
    }

    private protected override Guid FromBytes(ReadOnlySpan<byte> bytes)
    {
        if (bytes.Length != GuidSize)
        {
            var message = $"Stored Guid has {bytes.Length} bytes, expected {GuidSize}.";
            throw new ValueDoesNotFitException(message);
        }
        return new Guid(bytes, bigEndian: true);
    }

    /// <summary>Big-endian, as in the text form, so that other languages read the same Guid.</summary>
    private static void WriteBytes(Span<byte> destination, Guid value)
    {
        var written = value.TryWriteBytes(destination, bigEndian: true, out _);
        Debug.Assert(written, "A Guid always fits.");
    }
}

internal sealed class HashCodec<TContent>(FactsType type)
    : PropertyCodec<Hash<TContent>, NativeHash>(type, FactsKeep.Hash)
{
    internal override FactValue ToFactValue(Hash<TContent> value) => FactValue.FromHash(value.ToNative());

    private protected override bool TryReadRaw(in PropertyCell cell, out NativeHash raw) => cell.TryGetHash(out raw);

    private protected override Hash<TContent> FromRaw(in NativeHash raw, SchemaModel schema) => new(in raw);

    private protected override bool RawEquals(in NativeHash left, in NativeHash right) =>
        ((ReadOnlySpan<byte>) left.Bytes).SequenceEqual(right.Bytes);

    private protected override void AddRawHash(ref HashCode hash, in NativeHash raw) => hash.AddBytes(raw.Bytes);
}

internal sealed class FingerprintCodec<TContent>(FactsType type)
    : PropertyCodec<Fingerprint<TContent>, NativeText>(type, FactsKeep.Fingerprint)
{
    internal override FactValue ToFactValue(Fingerprint<TContent> value) => FactValue.FromFingerprint(value.Bytes);

    internal override void Write(PropertySink sink, Fingerprint<TContent> value) => sink.SetFingerprint(value.Bytes);

    private protected override bool TryReadRaw(in PropertyCell cell, out NativeText raw) =>
        cell.TryGetFingerprint(out raw);

    private protected override Fingerprint<TContent> FromRaw(in NativeText raw, SchemaModel schema) =>
        Fingerprint<TContent>.FromRaw(raw.AsSpan());

    private protected override bool RawEquals(in NativeText left, in NativeText right) =>
        left.AsSpan().SequenceEqual(right.AsSpan());

    private protected override void AddRawHash(ref HashCode hash, in NativeText raw) => hash.AddBytes(raw.AsSpan());
}

internal sealed class FileCodec() : PropertyCodec<FileContent, NativeFileData>(FactsType.File)
{
    internal override FactValue ToFactValue(FileContent value) => FactValue.FromFile(value);

    internal override void WriteCell(PropertySink sink, in PropertyCell cell)
    {
        var data = cell.GetFile();
        sink.SetFile(in data);
    }

    private protected override bool TryReadRaw(in PropertyCell cell, out NativeFileData raw) =>
        cell.TryGetFile(out raw);

    private protected override FileContent FromRaw(in NativeFileData raw, SchemaModel schema)
    {
        var folder = raw.GetInputFolder(schema);
        var path = raw.Path.ToString();
        var modifiedAt = FromUnixTicks(raw.File.ModifiedAt.Ticks);
        return new FileContent(folder, path, raw.File.Size, modifiedAt, raw.ContentHash);
    }

    private protected override bool RawEquals(in NativeFileData left, in NativeFileData right) =>
        left.HasSameContent(in right);

    private protected override void AddRawHash(ref HashCode hash, in NativeFileData raw) => raw.AddTo(ref hash);
}
