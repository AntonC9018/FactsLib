namespace FactsLib.Tests;

internal static class EngineKinds
{
    /// <summary>Finds the kind that a test did not keep when it declared it.</summary>
    internal static FactKind<TFact> FindKind<TFact>(this FactsEngine engine) where TFact : notnull
    {
        return new FactKind<TFact>(engine.Schema.RequireKindByType(typeof(TFact)));
    }
}
