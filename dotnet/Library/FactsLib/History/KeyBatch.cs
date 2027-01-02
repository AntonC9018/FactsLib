using FactsLib.Native;

namespace FactsLib;

/// <summary>A batch in native memory for the key that a call is about.</summary>
internal sealed class KeyBatch : IDisposable
{
    internal KeyBatch(EngineHandle engine)
    {
        var code = NativeMethods.BatchCreate(engine, out var batch, out var error);
        NativeCall.ThrowIfError(code, in error);
        Handle = batch;
    }

    internal nint Handle { get; }

    internal void Add<TKey>(SchemaModel schema, TKey key) where TKey : IFactKey =>
        new FactBatch(Handle, schema).AddKey(key);

    public void Dispose() => NativeMethods.BatchFree(Handle);
}
