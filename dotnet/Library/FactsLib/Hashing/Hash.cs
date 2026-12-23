using System.Buffers;
using System.Runtime.CompilerServices;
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
        using var utf8 = new Utf8Text(text, stackalloc byte[Utf8Text.ScratchSize]);
        var native = ComputeNativeHash(utf8.Bytes);
        return new Hash<string>(in native);
    }

    /// <summary>Hashes the UTF-8 bytes of <paramref name="text" /> without copying.</summary>
    public static Hash<string> Of(Accessor<string> text)
    {
        using var cell = text.GetCell();
        var native = ComputeNativeHash(cell.GetText().AsSpan());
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
        using var cell = bytes.GetCell();
        var native = ComputeNativeHash(cell.GetText().AsSpan());
        return new Hash<byte[]>(in native);
    }

    /// <summary>Streams <paramref name="bytes" /> through the engine's hasher.</summary>
    public static async Task<Hash<byte[]>> Of(Stream bytes, CancellationToken ct)
    {
        ArgumentNullException.ThrowIfNull(bytes);
        ct.ThrowIfCancellationRequested();

        var native = await ComputeNativeHash(prefix: default, bytes, ct)
            .ConfigureAwait(false);
        return new Hash<byte[]>(in native);
    }

    /// <summary>Hashes <paramref name="prefix" /> followed by the rest of <paramref name="bytes" />.</summary>
    internal static async Task<NativeHash> ComputeNativeHash(
        ReadOnlyMemory<byte> prefix,
        Stream bytes,
        CancellationToken ct)
    {
        var buffer = ArrayPool<byte>.Shared.Rent(StreamChunkSize);
        NativeHasher hasher = default;
        try
        {
            NativeCall.ThrowIfError(
                NativeMethods.HasherCreate(out hasher, out var error),
                in error);
            UpdateHasher(hasher, prefix.Span);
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
            return native;
        }
        finally
        {
            ArrayPool<byte>.Shared.Return(buffer);
            if (hasher.Id != 0)
            {
                _ = NativeMethods.HasherClose(hasher, out _);
            }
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

    private static unsafe void UpdateHasher(NativeHasher hasher, ReadOnlySpan<byte> chunk)
    {
        fixed (byte* ptr = chunk)
        {
            var text = NativeText.FromBytes(ptr, chunk.Length);
            var code = NativeMethods.HasherUpdate(hasher, text, out var error);
            NativeCall.ThrowIfError(code, in error);
        }
    }
}
