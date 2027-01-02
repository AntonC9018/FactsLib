namespace FactsLib;

public sealed partial class Partition
{
    /// <summary>Finds the manual entries for facts of kind <typeparamref name="TFact" />.</summary>
    public QueryResult<ManualEntry<TFact>> QueryManualEntries<TFact>(CancellationToken ct) where TFact : notnull
    {
        var kind = _engine.Schema.RequireKindByType(typeof(TFact));
        return NewManualEntries<TFact>(kind, filter: default, ct);
    }

    /// <summary>
    /// Finds the manual entries for facts of kind <typeparamref name="TFact" /> that match
    /// <paramref name="filter" />.
    /// </summary>
    /// <remarks>
    /// A filter that uses a property outside the key leaves out the facts that a user retracted.
    /// </remarks>
    public QueryResult<ManualEntry<TFact>> QueryManualEntries<TFact>(Filter<TFact> filter, CancellationToken ct)
        where TFact : notnull
    {
        var kind = _engine.Schema.RequireKindByType(typeof(TFact));
        return NewManualEntries<TFact>(kind, filter.RequireFor(kind), ct);
    }

    /// <summary>Finds the manual entries for facts of an untyped <paramref name="kind" />.</summary>
    public QueryResult<ManualEntry> QueryManualEntries(FactKind kind, CancellationToken ct)
    {
        var schema = _engine.Schema.RequireOwned(kind, nameof(kind));
        return NewManualEntries(schema, filter: default, ct);
    }

    /// <summary>
    /// Finds the manual entries for facts of an untyped <paramref name="kind" /> that match
    /// <paramref name="filter" />.
    /// </summary>
    /// <remarks>
    /// A filter that uses a property outside the key leaves out the facts that a user retracted.
    /// </remarks>
    public QueryResult<ManualEntry> QueryManualEntries(FactKind kind, Filter filter, CancellationToken ct)
    {
        var schema = _engine.Schema.RequireOwned(kind, nameof(kind));
        return NewManualEntries(schema, filter.RequireFor(schema), ct);
    }

    private QueryResult<ManualEntry<TFact>> NewManualEntries<TFact>(
        KindSchema kind,
        CompiledFilter filter,
        CancellationToken ct) where TFact : notnull
    {
        return NewResult(
            FactQuery.ManualEntries,
            kind,
            filter,
            readRow: static (page, index) => new ManualEntry<TFact>(new ManualEntryRow(page, index, isOutdated: false)),
            ct);
    }

    private QueryResult<ManualEntry> NewManualEntries(KindSchema kind, CompiledFilter filter, CancellationToken ct)
    {
        return NewResult(
            FactQuery.ManualEntries,
            kind,
            filter,
            readRow: static (page, index) => new ManualEntry(new ManualEntryRow(page, index, isOutdated: false)),
            ct);
    }

    /// <summary>
    /// Finds the manual entries whose jobs now output something else than when they were entered, for facts of kind
    /// <typeparamref name="TFact" />.
    /// </summary>
    public QueryResult<OutdatedManualEntry<TFact>> QueryOutdatedManualEntries<TFact>(CancellationToken ct)
        where TFact : notnull
    {
        var kind = _engine.Schema.RequireKindByType(typeof(TFact));
        return NewOutdatedManualEntries<TFact>(kind, filter: default, ct);
    }

    /// <summary>
    /// Finds the manual entries whose jobs now output something else than when they were entered, for facts of kind
    /// <typeparamref name="TFact" /> that match <paramref name="filter" />.
    /// </summary>
    /// <remarks>
    /// A filter that uses a property outside the key leaves out the facts that a user retracted.
    /// </remarks>
    public QueryResult<OutdatedManualEntry<TFact>> QueryOutdatedManualEntries<TFact>(
        Filter<TFact> filter,
        CancellationToken ct) where TFact : notnull
    {
        var kind = _engine.Schema.RequireKindByType(typeof(TFact));
        return NewOutdatedManualEntries<TFact>(kind, filter.RequireFor(kind), ct);
    }

    /// <summary>
    /// Finds the manual entries whose jobs now output something else than when they were entered, for facts of an
    /// untyped <paramref name="kind" />.
    /// </summary>
    public QueryResult<OutdatedManualEntry> QueryOutdatedManualEntries(FactKind kind, CancellationToken ct)
    {
        var schema = _engine.Schema.RequireOwned(kind, nameof(kind));
        return NewOutdatedManualEntries(schema, filter: default, ct);
    }

    /// <summary>
    /// Finds the manual entries whose jobs now output something else than when they were entered, for facts of an
    /// untyped <paramref name="kind" /> that match <paramref name="filter" />.
    /// </summary>
    /// <remarks>
    /// A filter that uses a property outside the key leaves out the facts that a user retracted.
    /// </remarks>
    public QueryResult<OutdatedManualEntry> QueryOutdatedManualEntries(
        FactKind kind,
        Filter filter,
        CancellationToken ct)
    {
        var schema = _engine.Schema.RequireOwned(kind, nameof(kind));
        return NewOutdatedManualEntries(schema, filter.RequireFor(schema), ct);
    }

    private QueryResult<OutdatedManualEntry<TFact>> NewOutdatedManualEntries<TFact>(
        KindSchema kind,
        CompiledFilter filter,
        CancellationToken ct) where TFact : notnull
    {
        return NewResult(
            FactQuery.OutdatedManualEntries,
            kind,
            filter,
            readRow: static (page, index) => new OutdatedManualEntry<TFact>(new OutdatedManualEntryRow(page, index)),
            ct);
    }

    private QueryResult<OutdatedManualEntry> NewOutdatedManualEntries(KindSchema kind, CompiledFilter filter, CancellationToken ct)
    {
        return NewResult(
            FactQuery.OutdatedManualEntries,
            kind,
            filter,
            readRow: static (page, index) => new OutdatedManualEntry(new OutdatedManualEntryRow(page, index)),
            ct);
    }

    /// <summary>Finds the facts that several jobs output of kind <typeparamref name="TFact" />.</summary>
    public QueryResult<Collision<TFact>> QueryCollisions<TFact>(CancellationToken ct) where TFact : notnull
    {
        var kind = _engine.Schema.RequireKindByType(typeof(TFact));
        return NewCollisions<TFact>(kind, filter: default, ct);
    }

    /// <summary>
    /// Finds the facts that several jobs output of kind <typeparamref name="TFact" /> that match
    /// <paramref name="filter" />.
    /// </summary>
    /// <exception cref="ArgumentException">The filter uses a property that is not in the key.</exception>
    public QueryResult<Collision<TFact>> QueryCollisions<TFact>(Filter<TFact> filter, CancellationToken ct)
        where TFact : notnull
    {
        var kind = _engine.Schema.RequireKindByType(typeof(TFact));
        return NewCollisions<TFact>(kind, filter.RequireFor(kind), ct);
    }

    /// <summary>Finds the facts that several jobs output of an untyped <paramref name="kind" />.</summary>
    public QueryResult<Collision> QueryCollisions(FactKind kind, CancellationToken ct)
    {
        var schema = _engine.Schema.RequireOwned(kind, nameof(kind));
        return NewCollisions(schema, filter: default, ct);
    }

    /// <summary>
    /// Finds the facts that several jobs output of an untyped <paramref name="kind" /> that match
    /// <paramref name="filter" />.
    /// </summary>
    /// <exception cref="ArgumentException">The filter uses a property that is not in the key.</exception>
    public QueryResult<Collision> QueryCollisions(FactKind kind, Filter filter, CancellationToken ct)
    {
        var schema = _engine.Schema.RequireOwned(kind, nameof(kind));
        return NewCollisions(schema, filter.RequireFor(schema), ct);
    }

    private QueryResult<Collision<TFact>> NewCollisions<TFact>(
        KindSchema kind,
        CompiledFilter filter,
        CancellationToken ct) where TFact : notnull
    {
        RequireOnlyKey(kind, filter);
        return NewResult(
            FactQuery.Collisions,
            kind,
            filter,
            readRow: static (page, index) => new Collision<TFact>(new CollisionRow(page, index)),
            ct);
    }

    private QueryResult<Collision> NewCollisions(KindSchema kind, CompiledFilter filter, CancellationToken ct)
    {
        RequireOnlyKey(kind, filter);
        return NewResult(
            FactQuery.Collisions,
            kind,
            filter,
            readRow: static (page, index) => new Collision(new CollisionRow(page, index)),
            ct);
    }

    private static void RequireOnlyKey(KindSchema kind, CompiledFilter filter)
    {
        if (!filter.UsesOnlyKey)
        {
            var message = $"A filter of collisions can only use the key of '{kind.Name}'.";
            throw new ArgumentException(message: message, paramName: nameof(filter));
        }
    }
}
