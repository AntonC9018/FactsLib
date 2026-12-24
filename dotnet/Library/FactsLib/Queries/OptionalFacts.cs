using System.ComponentModel;

namespace FactsLib;

/// <summary>Extension methods on <see cref="Facts" /> for optional value-type properties.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public static class OptionalStructFacts
{
    extension(Facts)
    {
        /// <summary>Reads an optional value-type extra property inside a query expression.</summary>
        public static T? GetValue<TFact, T>(TFact fact, OptionalPropertyId<TFact, T> property)
            where TFact : notnull where T : struct =>
            throw new InvalidOperationException("Facts.GetValue can only be used inside the lambda of a query or a declaration.");
    }
}

/// <summary>Extension methods on <see cref="Facts" /> for optional reference-type properties.</summary>
[EditorBrowsable(EditorBrowsableState.Never)]
public static class OptionalClassFacts
{
    extension(Facts)
    {
        /// <summary>Reads an optional reference-type extra property inside a query expression.</summary>
        public static T? GetValue<TFact, T>(TFact fact, OptionalPropertyId<TFact, T> property)
            where TFact : notnull where T : class =>
            throw new InvalidOperationException("Facts.GetValue can only be used inside the lambda of a query or a declaration.");
    }
}
