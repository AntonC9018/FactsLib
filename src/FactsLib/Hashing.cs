using System.Buffers;
using System.Runtime.CompilerServices;
using System.Text;
using FactsLib.Native;

namespace FactsLib;

[InlineArray(32)]
internal struct Bytes32
{
    private byte _first;
}

/// <summary>A BLAKE3-256 hash of a value of type <typeparamref name="T" />.</summary>
public readonly struct Hash<T> : IEquatable<Hash<T>>
{
    private readonly Bytes32 _bytes;

    internal Hash(ReadOnlySpan<byte> bytes)
    {
        if (bytes.Length != 32)
        {
            throw new ArgumentException(message: "A hash must be exactly 32 bytes.", paramName: nameof(bytes));
        }
        bytes.CopyTo(_bytes);
    }

    internal Hash(in NativeHash native)
    {
        ((ReadOnlySpan<byte>) native.Bytes).CopyTo(_bytes);
    }

    internal NativeHash ToNative()
    {
        NativeHash native = default;
        ((ReadOnlySpan<byte>) _bytes).CopyTo(native.Bytes);
        return native;
    }

    /// <summary>Returns the hash as 64 lowercase hexadecimal characters.</summary>
    public override string ToString() => Convert.ToHexStringLower(_bytes);

    /// <inheritdoc />
    public bool Equals(Hash<T> other) => ((ReadOnlySpan<byte>) _bytes).SequenceEqual(other._bytes);

    /// <inheritdoc />
    public override bool Equals(object? obj) => obj is Hash<T> other && Equals(other);

    /// <inheritdoc />
    public override int GetHashCode()
    {
        var hc = new HashCode();
        hc.AddBytes(_bytes);
        return hc.ToHashCode();
    }

    /// <summary>Compares two hashes for equality.</summary>
    public static bool operator ==(Hash<T> left, Hash<T> right) => left.Equals(right);

    /// <summary>Compares two hashes for inequality.</summary>
    public static bool operator !=(Hash<T> left, Hash<T> right) => !left.Equals(right);
}

/// <summary>Computes BLAKE3-256 hashes using the engine.</summary>
public static class Hash
{
    private const int StreamChunkSize = 65_536;

    /// <summary>Hashes the UTF-8 bytes of <paramref name="text" />.</summary>
    public static Hash<string> Of(string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        return HashUtf8<string>(text.AsSpan());
    }

    /// <summary>Hashes the UTF-8 bytes of <paramref name="text" /> without copying.</summary>
    public static Hash<string> Of(Accessor<string> text)
    {
        var native = ComputeNativeHash(text.GetUtf8Span());
        text.KeepAlive();
        return new Hash<string>(in native);
    }

    /// <summary>Hashes <paramref name="bytes" />.</summary>
    public static Hash<byte[]> Of(byte[] bytes)
    {
        ArgumentNullException.ThrowIfNull(bytes);
        var native = ComputeNativeHash(bytes);
        return new Hash<byte[]>(in native);
    }

    /// <summary>Hashes <paramref name="bytes" />.</summary>
    public static Hash<byte[]> Of(ReadOnlySpan<byte> bytes)
    {
        var native = ComputeNativeHash(bytes);
        return new Hash<byte[]>(in native);
    }

    /// <summary>Hashes <paramref name="bytes" /> without copying.</summary>
    public static Hash<byte[]> Of(Accessor<byte[]> bytes)
    {
        var native = ComputeNativeHash(bytes.GetBytesSpan());
        bytes.KeepAlive();
        return new Hash<byte[]>(in native);
    }

    /// <summary>Streams <paramref name="bytes" /> through the engine's hasher.</summary>
    public static async Task<Hash<byte[]>> Of(Stream bytes, CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(bytes);
        ct.ThrowIfCancellationRequested();

        NativeCall.ThrowIfError(
            NativeMethods.HasherCreate(out var hasher, out var error),
            in error);
        var buffer = ArrayPool<byte>.Shared.Rent(StreamChunkSize);
        try
        {
            while (true)
            {
                var memory = buffer.AsMemory(start: 0, length: StreamChunkSize);
                var read = await bytes.ReadAsync(memory, ct).ConfigureAwait(false);
                if (read == 0)
                {
                    break;
                }
                UpdateHasher(hasher, buffer.AsSpan(start: 0, length: read));
            }
            NativeCall.ThrowIfError(
                NativeMethods.HasherFinish(hasher, out var native, out error),
                in error);
            return new Hash<byte[]>(in native);
        }
        finally
        {
            ArrayPool<byte>.Shared.Return(buffer);
            _ = NativeMethods.HasherClose(hasher, out _);
        }
    }

    internal static unsafe NativeHash ComputeNativeHash(ReadOnlySpan<byte> bytes)
    {
        fixed (byte* ptr = bytes)
        {
            var text = NativeText.FromBytes(ptr, bytes.Length);
            var code = NativeMethods.Hash(text, out var hash);
            NativeCall.ThrowIfErrorCode(code);
            return hash;
        }
    }

    internal static unsafe void UpdateHasher(NativeHasher hasher, ReadOnlySpan<byte> chunk)
    {
        fixed (byte* ptr = chunk)
        {
            var text = NativeText.FromBytes(ptr, chunk.Length);
            var code = NativeMethods.HasherUpdate(hasher, text, out var error);
            NativeCall.ThrowIfError(code, in error);
        }
    }

    internal static Hash<T> HashUtf8<T>(ReadOnlySpan<char> text)
    {
        var maxBytes = Encoding.UTF8.GetMaxByteCount(text.Length);
        if (maxBytes <= 256)
        {
            Span<byte> stack = stackalloc byte[maxBytes];
            var written = Encoding.UTF8.GetBytes(text, stack);
            var native = ComputeNativeHash(stack[..written]);
            return new Hash<T>(in native);
        }

        var rented = ArrayPool<byte>.Shared.Rent(maxBytes);
        try
        {
            var written = Encoding.UTF8.GetBytes(text, rented);
            var span = rented.AsSpan(start: 0, length: written);
            var native = ComputeNativeHash(span);
            return new Hash<T>(in native);
        }
        finally
        {
            ArrayPool<byte>.Shared.Return(rented);
        }
    }
}

/// <summary>Computes fingerprints: raw bytes when shorter than 32 bytes, otherwise a BLAKE3-256 hash.</summary>
public static class Fingerprint
{
    internal const int MaxLength = 32;
    private const int StreamChunkSize = 65_536;

    /// <summary>Computes the fingerprint of the UTF-8 bytes of <paramref name="text" />.</summary>
    public static Fingerprint<string> Of(string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        var maxBytes = Encoding.UTF8.GetMaxByteCount(text.Length);
        if (maxBytes <= 256)
        {
            Span<byte> stack = stackalloc byte[maxBytes];
            var written = Encoding.UTF8.GetBytes(text, stack);
            return FromSpan<string>(stack[..written]);
        }

        var rented = ArrayPool<byte>.Shared.Rent(maxBytes);
        try
        {
            var written = Encoding.UTF8.GetBytes(text, rented);
            var span = rented.AsSpan(start: 0, length: written);
            return FromSpan<string>(span);
        }
        finally
        {
            ArrayPool<byte>.Shared.Return(rented);
        }
    }

    /// <summary>Computes the fingerprint of <paramref name="text" /> without copying.</summary>
    public static Fingerprint<string> Of(Accessor<string> text)
    {
        var result = FromSpan<string>(text.GetUtf8Span());
        text.KeepAlive();
        return result;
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
        var result = FromSpan<byte[]>(bytes.GetBytesSpan());
        bytes.KeepAlive();
        return result;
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

        NativeCall.ThrowIfError(
            NativeMethods.HasherCreate(out var hasher, out var error),
            in error);
        var buffer = ArrayPool<byte>.Shared.Rent(StreamChunkSize);
        try
        {
            Hash.UpdateHasher(hasher, prefix);
            while (true)
            {
                var memory = buffer.AsMemory(start: 0, length: StreamChunkSize);
                var read = await bytes.ReadAsync(memory, ct).ConfigureAwait(false);
                if (read == 0)
                {
                    break;
                }
                Hash.UpdateHasher(hasher, buffer.AsSpan(start: 0, length: read));
            }
            NativeCall.ThrowIfError(
                NativeMethods.HasherFinish(hasher, out var native, out error),
                in error);
            return Fingerprint<byte[]>.FromRaw(native.Bytes);
        }
        finally
        {
            ArrayPool<byte>.Shared.Return(buffer);
            _ = NativeMethods.HasherClose(hasher, out _);
        }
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

    internal byte[] ToArray()
    {
        ReadOnlySpan<byte> span = _bytes;
        return span[.._length].ToArray();
    }

    /// <summary>Returns the fingerprint as lowercase hexadecimal characters.</summary>
    public override string ToString()
    {
        ReadOnlySpan<byte> span = _bytes;
        return Convert.ToHexStringLower(span[.._length]);
    }

    /// <inheritdoc />
    public bool Equals(Fingerprint<T> other)
    {
        if (_length != other._length)
        {
            return false;
        }
        ReadOnlySpan<byte> left = _bytes;
        ReadOnlySpan<byte> right = other._bytes;
        if (left[.._length].SequenceEqual(right[..other._length]))
        {
            return true;
        }
        return false;
    }

    /// <inheritdoc />
    public override bool Equals(object? obj) => obj is Fingerprint<T> other && Equals(other);

    /// <inheritdoc />
    public override int GetHashCode()
    {
        ReadOnlySpan<byte> span = _bytes;
        var hc = new HashCode();
        hc.Add(_length);
        hc.AddBytes(span[.._length]);
        return hc.ToHashCode();
    }

    /// <summary>Compares two fingerprints for equality.</summary>
    public static bool operator ==(Fingerprint<T> left, Fingerprint<T> right) => left.Equals(right);

    /// <summary>Compares two fingerprints for inequality.</summary>
    public static bool operator !=(Fingerprint<T> left, Fingerprint<T> right) => !left.Equals(right);
}
