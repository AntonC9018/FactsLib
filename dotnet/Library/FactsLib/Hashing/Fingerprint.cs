using System.Diagnostics.CodeAnalysis;

namespace FactsLib;

/// <summary>Computes fingerprints: raw bytes when shorter than 32 bytes, otherwise a BLAKE3-256 hash.</summary>
public static class Fingerprint
{
    internal const int MaxLength = 32;

    /// <summary>Computes the fingerprint of the UTF-8 bytes of <paramref name="text" />.</summary>
    public static Fingerprint<string> Of(string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        using var utf8 = new Utf8Text(text, stackalloc byte[Utf8Text.ScratchSize]);
        return FromSpan<string>(utf8.Bytes);
    }

    /// <summary>Computes the fingerprint of <paramref name="text" /> without copying.</summary>
    public static Fingerprint<string> Of(Accessor<string> text)
    {
        using var cell = text.GetCell();
        return FromSpan<string>(cell.GetText().AsSpan());
    }

    /// <summary>Computes the fingerprint of <paramref name="bytes" />.</summary>
    public static Fingerprint<byte[]> Of(byte[] bytes)
    {
        ArgumentNullException.ThrowIfNull(bytes);
        return FromSpan<byte[]>(bytes);
    }

    /// <summary>Computes the fingerprint of <paramref name="bytes" />.</summary>
    public static Fingerprint<byte[]> Of(ReadOnlySpan<byte> bytes) =>
        FromSpan<byte[]>(bytes);

    /// <summary>Computes the fingerprint of <paramref name="bytes" /> without copying.</summary>
    public static Fingerprint<byte[]> Of(Accessor<byte[]> bytes)
    {
        using var cell = bytes.GetCell();
        return FromSpan<byte[]>(cell.GetText().AsSpan());
    }

    /// <summary>Streams <paramref name="bytes" /> into a fingerprint.</summary>
    public static async Task<Fingerprint<byte[]>> Of(Stream bytes, CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(bytes);
        ct.ThrowIfCancellationRequested();

        var prefix = new byte[MaxLength];
        var filled = 0;
        while (filled < MaxLength)
        {
            var remaining = MaxLength - filled;
            var slice = prefix.AsMemory(start: filled, length: remaining);
            var read = await bytes.ReadAsync(slice, ct).ConfigureAwait(false);
            if (read == 0)
            {
                var shortSlice = prefix.AsSpan(start: 0, length: filled);
                return Fingerprint<byte[]>.FromRaw(shortSlice);
            }
            filled += read;
        }

        var native = await Hash.ComputeNativeHash(prefix, bytes, ct)
            .ConfigureAwait(false);
        return Fingerprint<byte[]>.FromRaw(native.Bytes);
    }

    internal static Fingerprint<T> FromSpan<T>(ReadOnlySpan<byte> bytes)
    {
        if (bytes.Length < MaxLength)
        {
            return Fingerprint<T>.FromRaw(bytes);
        }
        var native = Hash.ComputeNativeHash(bytes);
        return Fingerprint<T>.FromRaw(native.Bytes);
    }
}

/// <summary>A compact value fingerprint (at most 32 bytes) for a property of type <typeparamref name="T" />.</summary>
public readonly struct Fingerprint<T> : IEquatable<Fingerprint<T>>
{
    private readonly Bytes32 _bytes;
    private readonly byte _length;

    private Fingerprint(ReadOnlySpan<byte> bytes)
    {
        if (bytes.Length > Fingerprint.MaxLength)
        {
            throw new ArgumentException(message: "A fingerprint cannot exceed 32 bytes.", paramName: nameof(bytes));
        }
        bytes.CopyTo(_bytes);
        _length = (byte) bytes.Length;
    }

    internal static Fingerprint<T> FromRaw(ReadOnlySpan<byte> bytes) => new(bytes);

    [UnscopedRef]
    internal ReadOnlySpan<byte> Bytes => ((ReadOnlySpan<byte>) _bytes)[.._length];

    /// <summary>Returns the fingerprint as lowercase hexadecimal characters.</summary>
    public override string ToString() => Convert.ToHexStringLower(Bytes);

    /// <inheritdoc />
    public bool Equals(Fingerprint<T> other) => Bytes.SequenceEqual(other.Bytes);

    /// <inheritdoc />
    public override bool Equals(object? obj) => obj is Fingerprint<T> other && Equals(other);

    /// <inheritdoc />
    public override int GetHashCode()
    {
        var hc = new HashCode();
        hc.Add(_length);
        hc.AddBytes(Bytes);
        return hc.ToHashCode();
    }

    /// <summary>Compares two fingerprints for equality.</summary>
    public static bool operator ==(Fingerprint<T> left, Fingerprint<T> right) => left.Equals(right);

    /// <summary>Compares two fingerprints for inequality.</summary>
    public static bool operator !=(Fingerprint<T> left, Fingerprint<T> right) => !left.Equals(right);
}
