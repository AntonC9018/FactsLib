using System.Linq.Expressions;
using FactsLib.Native;

namespace FactsLib;

// A filter is either a lambda or built from property ids; both are wanted.
#pragma warning disable CR1001
public sealed partial class Partition
{
    /// <summary>Finds the manual entries for facts of kind <typeparamref name="TFact" />.</summary>
    public QueryResult<ManualEntry<TFact>> QueryManualEntries<TFact>(CancellationToken ct) where TFact : notnull
    {
        var kind = _engine.Schema.RequireKindByType(typeof(TFact));
        return NewManualEntries<TFact>(kind, filter: null, residual: null, ct);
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
        return NewManualEntries<TFact>(kind, filter.RequireFor(kind), residual: null, ct);
    }

    /// <summary>
    /// Finds the manual entries for facts of kind <typeparamref name="TFact" /> that match the predicate.
    /// </summary>
    /// <remarks>
    /// A filter that uses a property outside the key leaves out the facts that a user retracted.
    /// </remarks>
    public QueryResult<ManualEntry<TFact>> QueryManualEntries<TFact>(
        Expression<Func<TFact, bool>> filter,
        CancellationToken ct) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(filter);
        var kind = _engine.Schema.RequireKindByType(typeof(TFact));
        var compiled = LambdaFilterCompiler.Compile(kind, filter);
        Func<ManualEntry<TFact>, bool>? residual = null;
        if (compiled.GetEntryFilter() is { } matches)
        {
            residual = matches;
        }
        return NewManualEntries(kind, compiled.Pushable, residual, ct);
    }

    /// <summary>Finds the manual entries for facts of an untyped <paramref name="kind" />.</summary>
    public QueryResult<ManualEntry> QueryManualEntries(FactKind kind, CancellationToken ct)
    {
        var schema = _engine.Schema.RequireOwned(kind, nameof(kind));
        return NewManualEntries(schema, filter: null, ct);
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
        FilterNode? filter,
        Func<ManualEntry<TFact>, bool>? residual,
        CancellationToken ct) where TFact : notnull
    {
        return new QueryResult<ManualEntry<TFact>>(
            new QueryPages(nameof(QueryManualEntries), this, NativeMethods.QueryManualEntries, kind, filter),
            readRow: static (page, index) => new ManualEntry<TFact>(new ManualEntryRow(page, index, isOutdated: false)),
            residual,
            ct);
    }

    private QueryResult<ManualEntry> NewManualEntries(KindSchema kind, FilterNode? filter, CancellationToken ct)
    {
        return new QueryResult<ManualEntry>(
            new QueryPages(nameof(QueryManualEntries), this, NativeMethods.QueryManualEntries, kind, filter),
            readRow: static (page, index) => new ManualEntry(new ManualEntryRow(page, index, isOutdated: false)),
            filter: null,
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
        return NewOutdatedManualEntries<TFact>(kind, filter: null, residual: null, ct);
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
        return NewOutdatedManualEntries<TFact>(kind, filter.RequireFor(kind), residual: null, ct);
    }

    /// <summary>
    /// Finds the manual entries whose jobs now output something else than when they were entered, for facts of kind
    /// <typeparamref name="TFact" /> that match the predicate.
    /// </summary>
    /// <remarks>
    /// A filter that uses a property outside the key leaves out the facts that a user retracted.
    /// </remarks>
    public QueryResult<OutdatedManualEntry<TFact>> QueryOutdatedManualEntries<TFact>(
        Expression<Func<TFact, bool>> filter,
        CancellationToken ct) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(filter);
        var kind = _engine.Schema.RequireKindByType(typeof(TFact));
        var compiled = LambdaFilterCompiler.Compile(kind, filter);
        Func<OutdatedManualEntry<TFact>, bool>? residual = null;
        if (compiled.GetEntryFilter() is { } matches)
        {
            residual = outdated => matches(outdated.Entry);
        }
        return NewOutdatedManualEntries(kind, compiled.Pushable, residual, ct);
    }

    /// <summary>
    /// Finds the manual entries whose jobs now output something else than when they were entered, for facts of an
    /// untyped <paramref name="kind" />.
    /// </summary>
    public QueryResult<OutdatedManualEntry> QueryOutdatedManualEntries(FactKind kind, CancellationToken ct)
    {
        var schema = _engine.Schema.RequireOwned(kind, nameof(kind));
        return NewOutdatedManualEntries(schema, filter: null, ct);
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
        FilterNode? filter,
        Func<OutdatedManualEntry<TFact>, bool>? residual,
        CancellationToken ct) where TFact : notnull
    {
        return new QueryResult<OutdatedManualEntry<TFact>>(
            new QueryPages(
                nameof(QueryOutdatedManualEntries),
                this,
                NativeMethods.QueryOutdatedManualEntries,
                kind,
                filter),
            readRow: static (page, index) => new OutdatedManualEntry<TFact>(new OutdatedManualEntryRow(page, index)),
            residual,
            ct);
    }

    private QueryResult<OutdatedManualEntry> NewOutdatedManualEntries(
        KindSchema kind,
        FilterNode? filter,
        CancellationToken ct)
    {
        return new QueryResult<OutdatedManualEntry>(
            new QueryPages(
                nameof(QueryOutdatedManualEntries),
                this,
                NativeMethods.QueryOutdatedManualEntries,
                kind,
                filter),
            readRow: static (page, index) => new OutdatedManualEntry(new OutdatedManualEntryRow(page, index)),
            filter: null,
            ct);
    }

    /// <summary>Finds the facts that several jobs output of kind <typeparamref name="TFact" />.</summary>
    public QueryResult<Collision<TFact>> QueryCollisions<TFact>(CancellationToken ct) where TFact : notnull
    {
        var kind = _engine.Schema.RequireKindByType(typeof(TFact));
        return NewCollisions<TFact>(kind, filter: null, residual: null, ct);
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
        return NewCollisions<TFact>(kind, filter.RequireFor(kind), residual: null, ct);
    }

    /// <summary>
    /// Finds the facts that several jobs output of kind <typeparamref name="TFact" /> that match the predicate.
    /// </summary>
    /// <exception cref="ArgumentException">The filter uses a property that is not in the key.</exception>
    public QueryResult<Collision<TFact>> QueryCollisions<TFact>(
        Expression<Func<TFact, bool>> filter,
        CancellationToken ct) where TFact : notnull
    {
        ArgumentNullException.ThrowIfNull(filter);
        var kind = _engine.Schema.RequireKindByType(typeof(TFact));
        var compiled = LambdaFilterCompiler.Compile(kind, filter);
        if (!compiled.ResidualUsesOnlyKey)
        {
            throw NotOnlyKey(kind);
        }
        Func<Collision<TFact>, bool>? residual = null;
        if (compiled.Residual is { } matches)
        {
            residual = collision => matches(collision.Key);
        }
        return NewCollisions(kind, compiled.Pushable, residual, ct);
    }

    /// <summary>Finds the facts that several jobs output of an untyped <paramref name="kind" />.</summary>
    public QueryResult<Collision> QueryCollisions(FactKind kind, CancellationToken ct)
    {
        var schema = _engine.Schema.RequireOwned(kind, nameof(kind));
        return NewCollisions(schema, filter: null, ct);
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
        FilterNode? filter,
        Func<Collision<TFact>, bool>? residual,
        CancellationToken ct) where TFact : notnull
    {
        RequireOnlyKey(kind, filter);
        return new QueryResult<Collision<TFact>>(
            new QueryPages(nameof(QueryCollisions), this, NativeMethods.QueryCollisions, kind, filter),
            readRow: static (page, index) => new Collision<TFact>(new CollisionRow(page, index)),
            residual,
            ct);
    }

    private QueryResult<Collision> NewCollisions(KindSchema kind, FilterNode? filter, CancellationToken ct)
    {
        RequireOnlyKey(kind, filter);
        return new QueryResult<Collision>(
            new QueryPages(nameof(QueryCollisions), this, NativeMethods.QueryCollisions, kind, filter),
            readRow: static (page, index) => new Collision(new CollisionRow(page, index)),
            filter: null,
            ct);
    }

    private static void RequireOnlyKey(KindSchema kind, FilterNode? filter)
    {
        if (filter is { UsesOnlyKey: false })
        {
            throw NotOnlyKey(kind);
        }
    }

    private static ArgumentException NotOnlyKey(KindSchema kind)
    {
        var message = $"A filter of collisions can only use the key of '{kind.Name}'.";
        return new ArgumentException(message: message, paramName: "filter");
    }
}
#pragma warning restore CR1001
