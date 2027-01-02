using FactsLib.Native;

namespace FactsLib;

/// <summary>A batch in native memory for the key that a call is about.</summary>
internal sealed class KeyBatch : MemoryHandle
{
    internal KeyBatch(EngineHandle engine)
    {
        var code = NativeMethods.BatchCreate(engine, out var batch, out var error);
        NativeCall.ThrowIfError(code, in error);
        SetHandle(batch);
    }

    internal void Add<TKey>(SchemaModel schema, TKey key) where TKey : IFactKey =>
        new FactBatch(handle, schema).AddKey(key);

    protected override void Free(nint memory) => NativeMethods.BatchFree(memory);
}
