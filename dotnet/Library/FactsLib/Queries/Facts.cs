namespace FactsLib;

/// <summary>For query lambdas: reads a property that the fact class does not have.</summary>
public static class Facts
{
    /// <summary>Reads a required extra property inside a query expression.</summary>
    public static T GetValue<TFact, T>(TFact fact, PropertyId<TFact, T> property)
        where TFact : notnull where T : notnull =>
        throw new InvalidOperationException("Facts.GetValue can only be used inside the lambda of a query or a declaration.");
}
