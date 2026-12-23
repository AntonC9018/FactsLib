using FactsLib.Native;

namespace FactsLib;

/// <summary>Writes the host's facts and keys to a batch of the engine.</summary>
/// <param name="batch">The batch, which the creator of this frees.</param>
/// <param name="schema">The declarations that the facts must belong to.</param>
internal readonly struct FactBatch(nint batch, SchemaModel schema)
{
    internal void AddObject<TFact>(TFact fact) where TFact : notnull =>
        AddObjects(new ReadOnlySpan<TFact>(in fact));

    internal void AddObjects<TFact>(IEnumerable<TFact> facts) where TFact : notnull
    {
        var kind = schema.RequireKindByType(typeof(TFact));
        var target = new BatchRowTarget(batch, kind);
        foreach (var fact in facts)
        {
            AddObject(kind, fact, target);
        }
    }

    internal void AddObjects<TFact>(ReadOnlySpan<TFact> facts) where TFact : notnull
    {
        var kind = schema.RequireKindByType(typeof(TFact));
        var target = new BatchRowTarget(batch, kind);
        foreach (var fact in facts)
        {
            AddObject(kind, fact, target);
        }
    }

    private void AddObject<TFact>(KindSchema kind, TFact fact, BatchRowTarget target) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(fact);
        var code = NativeMethods.BatchAdd(batch, kind.NativeId, out var error);
        NativeCall.ThrowIfError(code, in error);
        kind.WriteObject(fact, target);
    }

    internal void AddFacts<TFact>(IEnumerable<TFact> facts) where TFact : struct, IBufferedFact
    {
        foreach (var fact in facts)
        {
            AddFact(fact);
        }
    }

    internal void AddFacts<TFact>(ReadOnlySpan<TFact> facts) where TFact : struct, IBufferedFact
    {
        foreach (var fact in facts)
        {
            AddFact(fact);
        }
    }

    internal void AddFact<TFact>(TFact fact) where TFact : struct, IBufferedFact
    {
        var buffer = fact.RequireBuffer();
        schema.EnsureKindOwned(buffer.Kind);
        buffer.WriteFactToBatch(batch);
    }

    internal void AddKeys<TKey>(IEnumerable<TKey> keys) where TKey : IFactKey
    {
        foreach (var key in keys)
        {
            AddKey(key);
        }
    }

    internal void AddKeys<TKey>(ReadOnlySpan<TKey> keys) where TKey : IFactKey
    {
        foreach (var key in keys)
        {
            AddKey(key);
        }
    }

    internal void AddKey<TKey>(TKey key) where TKey : IFactKey
    {
        if (key is null)
        {
            throw new ArgumentNullException(nameof(key));
        }
        key.WriteToBatch(schema, batch);
    }
}
