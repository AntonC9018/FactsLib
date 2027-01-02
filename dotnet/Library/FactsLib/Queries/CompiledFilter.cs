namespace FactsLib;

/// <summary>A filter in the form that queries use.</summary>
/// <param name="Engine">What the engine checks. Null accepts every fact.</param>
/// <param name="Library">What the engine cannot check. Null accepts every fact.</param>
internal readonly record struct CompiledFilter(FilterNode? Engine, LibraryFilter? Library = null)
{
    /// <summary>Whether it can be checked with only the key of a fact.</summary>
    internal bool UsesOnlyKey => Engine is not { UsesOnlyKey: false } && Library is not { UsesOnlyKey: false };

    internal CompiledFilter And(CompiledFilter other)
    {
        var engine = FilterNode.And(left: Engine, right: other.Engine);
        var library = LibraryFilter.And(left: Library, right: other.Library);
        return new CompiledFilter(engine, library);
    }

    /// <exception cref="ArgumentException">The engine cannot check all of it.</exception>
    internal FilterNode RequireOnlyEngine()
    {
        if (Library is not null || Engine is not { } engine)
        {
            throw new ArgumentException(
                "The engine cannot check all of a filter, so the filter can only be combined with &. "
                + "Write the whole condition in one lambda instead.");
        }
        return engine;
    }
}

/// <summary>The part of a filter that the library checks itself.</summary>
/// <param name="Matches">Checks a fact.</param>
/// <param name="UsesOnlyKey">Whether it can be checked with only the key of a fact.</param>
internal sealed record LibraryFilter(Func<RowLocation, bool> Matches, bool UsesOnlyKey)
{
    internal static LibraryFilter? And(LibraryFilter? left, LibraryFilter? right)
    {
        if (left is null)
        {
            return right;
        }
        if (right is null)
        {
            return left;
        }
        return new LibraryFilter(
            row => left.Matches(row) && right.Matches(row),
            UsesOnlyKey: left.UsesOnlyKey && right.UsesOnlyKey);
    }
}
