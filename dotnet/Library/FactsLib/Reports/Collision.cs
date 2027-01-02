using FactsLib.Native;

namespace FactsLib;

/// <summary>
/// A fact that several jobs output. The version of one counts, and the others are held back. It can be read until
/// the query result or the engine is disposed.
/// </summary>
public readonly struct Collision<TFact> where TFact : notnull
{
    private readonly CollisionRow _row;

    internal Collision(CollisionRow row)
    {
        _row = row;
    }

    /// <summary>The fact, of which only the key can be read.</summary>
    public Accessor<TFact> Key => _row.Key.ToFact<TFact>();

    /// <summary>The job that joined first, and its version, which counts unless there is a manual entry.</summary>
    public Candidate<TFact> Holder => new(_row.GetCandidate(0));

    /// <summary>The other jobs and their versions, in the order in which they would take over.</summary>
    public CandidateList<Candidate<TFact>> HeldBack =>
        new(_row, static candidate => new Candidate<TFact>(candidate));

    /// <summary>Whether the jobs output different values.</summary>
    public bool Differs => _row.Read().Differs;

    /// <summary>Whether a user entered the fact, so that none of the jobs' versions counts.</summary>
    public bool HasManualEntry => _row.Read().HasManualEntry;
}

/// <inheritdoc cref="Collision{TFact}" />
public readonly struct Collision
{
    private readonly CollisionRow _row;

    internal Collision(CollisionRow row)
    {
        _row = row;
    }

    /// <inheritdoc cref="Collision{TFact}.Key" />
    public Accessor Key => _row.Key.ToFact();

    /// <inheritdoc cref="Collision{TFact}.Holder" />
    public Candidate Holder => new(_row.GetCandidate(0));

    /// <inheritdoc cref="Collision{TFact}.HeldBack" />
    public CandidateList<Candidate> HeldBack => new(_row, static candidate => new Candidate(candidate));

    /// <inheritdoc cref="Collision{TFact}.Differs" />
    public bool Differs => _row.Read().Differs;

    /// <inheritdoc cref="Collision{TFact}.HasManualEntry" />
    public bool HasManualEntry => _row.Read().HasManualEntry;
}

/// <summary>What one job of a collision outputs.</summary>
public readonly struct Candidate<TFact> where TFact : notnull
{
    private readonly CandidateRow _row;

    internal Candidate(CandidateRow row)
    {
        _row = row;
    }

    /// <summary>The job.</summary>
    public JobReference Job => _row.Job;

    /// <summary>What the job says that the fact is.</summary>
    public Accessor<TFact> Fact => _row.Fact.ToFact<TFact>();

    /// <inheritdoc />
    public override string ToString() => $"{Job}: {Fact}";
}

/// <inheritdoc cref="Candidate{TFact}" />
public readonly struct Candidate
{
    private readonly CandidateRow _row;

    internal Candidate(CandidateRow row)
    {
        _row = row;
    }

    /// <inheritdoc cref="Candidate{TFact}.Job" />
    public JobReference Job => _row.Job;

    /// <inheritdoc cref="Candidate{TFact}.Fact" />
    public Accessor Fact => _row.Fact.ToFact();

    /// <inheritdoc />
    public override string ToString() => $"{Job}: {Fact}";
}

/// <summary>A row of a page of collisions.</summary>
internal readonly struct CollisionRow(CollisionPage page, uint index)
{
    internal RowLocation Key => new(RequirePage().Keys, index);

    internal NativeCollision Read()
    {
        return RequirePage()
            .ReadCollision(index);
    }

    /// <summary>The first candidate is the holder.</summary>
    internal CandidateRow GetCandidate(uint candidate) => new(RequirePage(), collision: index, index: candidate);

    private CollisionPage RequirePage() =>
        page ?? throw new InvalidOperationException("The collision is not initialized.");
}

/// <summary>One of the candidates of a collision.</summary>
internal readonly struct CandidateRow(CollisionPage page, uint collision, uint index)
{
    internal JobReference Job => RequirePage().Others.GetJob(Read().Job);

    internal RowLocation Fact => RequirePage().Others.GetFact(Read().Fact);

    private NativeCandidate Read()
    {
        return RequirePage()
            .ReadCandidate(collision: collision, index: index);
    }

    private CollisionPage RequirePage() =>
        page ?? throw new InvalidOperationException("The candidate is not initialized.");
}
