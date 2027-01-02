using System.Globalization;

namespace FactsLib;

/// <summary>The version of the code that does the work of a rule, at least 1.</summary>
public readonly record struct ImplementationVersion(int Value)
{
    /// <inheritdoc />
    public override string ToString() => Value.ToString(CultureInfo.InvariantCulture);
}
