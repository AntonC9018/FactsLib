using System.Runtime.InteropServices;

namespace FactsLib.Native;

/// <summary>Texts that the engine can read until this is disposed.</summary>
internal sealed unsafe class PinnedTexts : IDisposable
{
    private readonly NativeText[] _texts;
    private readonly List<GCHandle> _pinned = [];

    /// <param name="texts">The texts. Null becomes an empty one.</param>
    internal PinnedTexts(string?[] texts)
    {
        _texts = new NativeText[texts.Length];
        for (var i = 0; i < texts.Length; i++)
        {
            var bytes = NativeCall.ToUtf8Bytes(texts[i]);
            _texts[i] = NativeText.FromBytes((byte*) Pin(bytes), bytes.Length);
        }
    }

    internal NativeTexts Get()
    {
        return new NativeTexts
        {
            Items = _texts.Length == 0 ? null : (NativeText*) Pin(_texts),
            Count = (uint) _texts.Length,
        };
    }

    private nint Pin(Array array)
    {
        var handle = GCHandle.Alloc(array, GCHandleType.Pinned);
        _pinned.Add(handle);
        return handle.AddrOfPinnedObject();
    }

    public void Dispose()
    {
        foreach (var handle in _pinned)
        {
            handle.Free();
        }
        _pinned.Clear();
    }
}
