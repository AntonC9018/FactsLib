namespace FactsLib;

/// <summary>
/// A fact that a job read before and now, if something that the job depends on differs. It can be read until the
/// query result or the engine is disposed.
/// </summary>
public readonly struct InputChange
{
    private readonly string? _name;

    internal InputChange(string name, Accessor? before, Accessor? after)
    {
        _name = name;
        Before = before;
        After = after;
    }

    /// <summary>The name of the input, such as <c>Page</c>.</summary>
    public string Name => _name ?? throw new InvalidOperationException("The InputChange is not initialized.");

    /// <summary>What the job read before, or null if it did not read this fact.</summary>
    public Accessor? Before { get; }

    /// <summary>What the job reads now, or null if it no longer reads this fact.</summary>
    public Accessor? After { get; }

    /// <inheritdoc />
    public override string ToString() => $"{Name}: {Before?.ToString() ?? "nothing"} -> {After?.ToString() ?? "nothing"}";
}
