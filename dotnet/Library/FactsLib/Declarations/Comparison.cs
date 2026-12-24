using FactsLib.Native;

namespace FactsLib;

/// <summary>How two values are compared. Null equals null, and differs from any value.</summary>
public enum Comparison
{
    /// <summary>Both are the same.</summary>
    Equal,

    /// <summary>They differ.</summary>
    NotEqual,
}

internal static class Comparisons
{
    internal static Comparison RequireDefined(this Comparison comparison)
    {
        if (!Enum.IsDefined(comparison))
        {
            throw new ArgumentOutOfRangeException(
                paramName: nameof(comparison),
                actualValue: comparison,
                message: "The comparison is not defined.");
        }
        return comparison;
    }

    internal static FactsComparison ToNative(this Comparison comparison) =>
        comparison == Comparison.Equal ? FactsComparison.Equal : FactsComparison.NotEqual;
}
