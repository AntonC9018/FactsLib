namespace FactsLib;

/// <summary>When to hash a file that was recorded before.</summary>
public enum FileHashing
{
    /// <summary>
    /// Only if its size or modification time is another. So an edit that kept both is not noticed.
    /// </summary>
    IfSizeOrTimeChanged,

    /// <summary>Always, even if its size and time are as recorded.</summary>
    Always,
}
