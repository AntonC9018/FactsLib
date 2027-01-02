namespace FactsLib;

/// <summary>
/// An input of a job for which a fact that the rule needs does not exist. It can be read until the query result or
/// the engine is disposed.
/// </summary>
public readonly struct MissingInput
{
    private readonly string? _name;
    private readonly IReadOnlyList<Accessor>? _factsWithoutMatch;

    internal MissingInput(string name, IReadOnlyList<Accessor> factsWithoutMatch)
    {
        _name = name;
        _factsWithoutMatch = factsWithoutMatch;
    }

    /// <summary>The name of the input, such as <c>Classification</c>.</summary>
    public string Name => _name ?? throw NotInitialized();

    /// <summary>
    /// The facts of earlier inputs that must each find a fact for this one, and found none. Only their keys can be read.
    /// Empty if it is enough that nothing was found at all.
    /// </summary>
    public IReadOnlyList<Accessor> FactsWithoutMatch => _factsWithoutMatch ?? throw NotInitialized();

    /// <inheritdoc />
    public override string ToString() =>
        FactsWithoutMatch.Count == 0 ? Name : $"{Name} for {string.Join(separator: ", ", FactsWithoutMatch)}";

    private static InvalidOperationException NotInitialized() => new("The MissingInput is not initialized.");
}
