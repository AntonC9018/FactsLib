using System.Buffers;
using System.Text;

namespace FactsLib;

/// <summary>The UTF-8 bytes of a text, in the caller's scratch memory if they fit, otherwise in a pooled array.</summary>
internal readonly ref struct Utf8Text : IDisposable
{
    internal const int ScratchSize = 256;

    private readonly byte[]? _rented;

    internal Utf8Text(ReadOnlySpan<char> text, Span<byte> scratch)
    {
        var maxLength = Encoding.UTF8.GetMaxByteCount(text.Length);
        var buffer = scratch;
        if (maxLength > scratch.Length)
        {
            _rented = ArrayPool<byte>.Shared.Rent(maxLength);
            buffer = _rented;
        }
        var length = Encoding.UTF8.GetBytes(text, buffer);
        Bytes = buffer[..length];
    }

    internal ReadOnlySpan<byte> Bytes { get; }

    public void Dispose()
    {
        if (_rented is not null)
        {
            ArrayPool<byte>.Shared.Return(_rented);
        }
    }
}
