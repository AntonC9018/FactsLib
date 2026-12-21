using System.Text;
using FactsLib.Native;

namespace FactsLib;

internal enum FactValueKind
{
    Missing = 0,
    Integer = 1,
    Timestamp = 2,

    /// <summary>Text or bytes.</summary>
    Text = 3,
    Hash = 4,
    Fingerprint = 5,
    File = 6,
}

/// <summary>A copy of a property value, in the form the engine takes it.</summary>
internal readonly struct FactValue
{
    private readonly FactValueKind _kind;
    private readonly long _integer;
    private readonly byte[]? _bytes;
    private readonly NativeHash _hash;
    private readonly FileContent? _file;

    private FactValue(
        FactValueKind kind,
        long integer = 0,
        byte[]? bytes = null,
        NativeHash hash = default,
        FileContent? file = null)
    {
        _kind = kind;
        _integer = integer;
        _bytes = bytes;
        _hash = hash;
        _file = file;
    }

    internal static FactValue Missing => default;

    internal static FactValue FromInteger(long value) => new(FactValueKind.Integer, integer: value);

    internal static FactValue FromTimestamp(long unixTicks) =>
        new(FactValueKind.Timestamp, integer: unixTicks);

    internal static FactValue FromText(ReadOnlySpan<char> text)
    {
        var utf8 = new byte[Encoding.UTF8.GetByteCount(text)];
        Encoding.UTF8.GetBytes(text, utf8);
        return new FactValue(FactValueKind.Text, bytes: utf8);
    }

    /// <summary>Copies UTF-8 text or bytes.</summary>
    internal static FactValue FromBytes(ReadOnlySpan<byte> bytes) =>
        new(FactValueKind.Text, bytes: bytes.ToArray());

    internal static FactValue FromHash(NativeHash hash) => new(FactValueKind.Hash, hash: hash);

    internal static FactValue FromFingerprint(ReadOnlySpan<byte> fingerprint) =>
        new(FactValueKind.Fingerprint, bytes: fingerprint.ToArray());

    internal static FactValue FromFile(FileContent file) => new(FactValueKind.File, file: file);

    internal void WriteToBatch(nint batch, uint property)
    {
        if (_kind != FactValueKind.Missing)
        {
            WriteTo(PropertySink.ForBatch(batch, property));
        }
    }

    internal void WriteTo(PropertySink sink)
    {
        switch (_kind)
        {
            case FactValueKind.Integer:
                sink.SetInteger(_integer);
                return;
            case FactValueKind.Timestamp:
                sink.SetTimestamp(new NativeTimestamp(_integer));
                return;
            case FactValueKind.Text:
                sink.SetText(_bytes);
                return;
            case FactValueKind.Hash:
                sink.SetHash(in _hash);
                return;
            case FactValueKind.Fingerprint:
                sink.SetFingerprint(_bytes);
                return;
            case FactValueKind.File:
                sink.SetFile(_file!);
                return;
            default:
                var message = $"A fact value of kind {_kind} cannot be written.";
                throw new ArgumentException(message);
        }
    }
}
