using System.Buffers;
using System.Text;

namespace FactsLib;

/// <summary>The UTF-8 bytes of a text, in the caller's scratch memory if they fit, otherwise in a pooled array.</summary>
internal readonly ref struct Utf8Text : IDisposable
{
    internal const int ScratchSize = 256;

    private static readonly UTF8Encoding StrictUtf8 = new(
        encoderShouldEmitUTF8Identifier: false,
        throwOnInvalidBytes: true);

    private readonly byte[]? _rented;

    internal Utf8Text(ReadOnlySpan<char> text, Span<byte> scratch)
    {
        var maxLength = StrictUtf8.GetMaxByteCount(text.Length);
        var buffer = scratch;
        byte[]? rented = null;
        if (maxLength > scratch.Length)
        {
            rented = ArrayPool<byte>.Shared.Rent(maxLength);
            buffer = rented;
        }
        try
        {
            var length = StrictUtf8.GetBytes(text, buffer);
            _rented = rented;
            Bytes = buffer[..length];
        }
        catch (EncoderFallbackException ex)
        {
            if (rented is not null)
            {
                ArrayPool<byte>.Shared.Return(rented);
            }
            throw new ArgumentException("Text contains invalid UTF-16 surrogate characters.", ex);
        }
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
