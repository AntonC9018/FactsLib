using FactsLib.Native;

namespace FactsLib;

/// <summary>Flags describing a declared property.</summary>
[Flags]
public enum PropertyFlags
{
    /// <summary>A normal property.</summary>
    None = 0,

    /// <summary>Part of the fact kind's identifying key.</summary>
    Key = 1,
}

internal static class PropertyFlagsConversion
{
    internal static FactsPropertyFlags ToNative(this PropertyFlags flags)
    {
        return flags switch
        {
            PropertyFlags.None => FactsPropertyFlags.None,
            PropertyFlags.Key => FactsPropertyFlags.Key,
            _ => throw new ArgumentOutOfRangeException(nameof(flags), flags, "Unknown property flags."),
        };
    }
}
