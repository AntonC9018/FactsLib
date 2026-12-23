using System.Globalization;

namespace FactsLib;

/// <summary>The id of a run in the database.</summary>
public readonly record struct RunId(long Value)
{
    /// <inheritdoc />
    public override string ToString() => Value.ToString(CultureInfo.InvariantCulture);
}

/// <summary>The id of an attempt in the database.</summary>
public readonly record struct AttemptId(long Value)
{
    /// <inheritdoc />
    public override string ToString() => Value.ToString(CultureInfo.InvariantCulture);
}
