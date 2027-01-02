using FactsLib.Native;

namespace FactsLib;

/// <summary>
/// Everything that a fact was made from. Its facts can be read until it is disposed, or the engine is.
/// </summary>
public sealed class Lineage : IDisposable, IDataOwner
{
    private readonly FactsEngine _engine;
    private volatile bool _disposed;

    /// <param name="handle">Frees the lineage in native memory.</param>
    /// <param name="engine">What the facts came from.</param>
    internal Lineage(LineageHandle handle, FactsEngine engine)
    {
        _engine = engine;
        var factsCode = NativeMethods.LineageFacts(handle, out var data);
        NativeCall.ThrowIfErrorCode(factsCode);
        var rowSets = new RowSets(new NativeData(data, owner: this, memory: handle), engine.Schema);
        var nodes = ReadFacts(handle, rowSets);
        var facts = Array.ConvertAll(nodes, static node => node.Fact);
        var jobs = ReadJobs(handle, rowSets, engine.Schema, facts);
        foreach (var (fact, job) in nodes)
        {
            fact.MadeBy = job is { } index ? jobs[index] : null;
        }
        Facts = facts;
        Jobs = jobs;
    }

    /// <summary>The fact that the lineage is of.</summary>
    public LineageFact Start => Facts[0];

    /// <summary>Every fact, each once. The first one is <see cref="Start" />.</summary>
    public IReadOnlyList<LineageFact> Facts { get; }

    /// <summary>Every job that made one of the facts. Each comes after those that made what it read.</summary>
    public IReadOnlyList<LineageJob> Jobs { get; }

    /// <summary>Makes reading the facts an error. Their memory is freed once nothing refers to it.</summary>
    public void Dispose() => _disposed = true;

    void IDataOwner.ThrowIfClosed()
    {
        _engine.Calls.ThrowIfClosed();
        ObjectDisposedException.ThrowIf(_disposed, this);
    }

    private static FactNode[] ReadFacts(LineageHandle handle, RowSets rowSets)
    {
        var countCode = NativeMethods.LineageFactCount(handle, out var count);
        NativeCall.ThrowIfErrorCode(countCode);
        var nodes = new FactNode[count];
        for (uint index = 0; index < count; index++)
        {
            var code = NativeMethods.GetLineageFact(handle, index, out var fact);
            NativeCall.ThrowIfErrorCode(code);
            var accessor = rowSets.GetFact(fact.Fact)
                .ToFact();
            var lineageFact = new LineageFact(accessor, isManual: fact.IsManual);
            uint? job = fact.HasJob ? fact.Job : null;
            nodes[index] = new FactNode(lineageFact, job);
        }
        return nodes;
    }

    private static LineageJob[] ReadJobs(
        LineageHandle handle,
        RowSets rowSets,
        SchemaModel schema,
        LineageFact[] facts)
    {
        var countCode = NativeMethods.LineageJobCount(handle, out var count);
        NativeCall.ThrowIfErrorCode(countCode);
        var jobs = new LineageJob[count];
        for (uint index = 0; index < count; index++)
        {
            var code = NativeMethods.GetLineageJob(handle, index, out var job);
            NativeCall.ThrowIfErrorCode(code);
            var rule = schema.GetRule(job.Job.Rule);
            var reads = new LineageRead[job.ReadCount];
            for (uint read = 0; read < job.ReadCount; read++)
            {
                reads[read] = ReadRead(handle, rule, facts, job: index, read: read);
            }
            var reference = rowSets.GetJob(in job.Job);
            jobs[index] = new LineageJob(reference, job.Attempt, reads);
        }
        return jobs;
    }

    private static LineageRead ReadRead(
        LineageHandle handle,
        RuleSchema rule,
        LineageFact[] facts,
        uint job,
        uint read)
    {
        var readCode = NativeMethods.GetLineageRead(handle, job: job, index: read, out var native);
        NativeCall.ThrowIfErrorCode(readCode);
        var found = new LineageFact[native.FactCount];
        for (uint index = 0; index < native.FactCount; index++)
        {
            var code = NativeMethods.GetLineageReadFact(handle, job: job, read: read, index: index, fact: out var fact);
            NativeCall.ThrowIfErrorCode(code);
            found[index] = facts[fact];
        }
        var input = rule.GetInput(native.Input);
        return new LineageRead(input.Name, found);
    }

    /// <param name="Fact">The fact.</param>
    /// <param name="Job">The index of the job that made it, or null if none did.</param>
    private readonly record struct FactNode(LineageFact Fact, uint? Job);
}

/// <summary>A fact of a lineage, in the version that was read.</summary>
public sealed class LineageFact
{
    internal LineageFact(Accessor fact, bool isManual)
    {
        Fact = fact;
        IsManual = isManual;
    }

    /// <summary>The fact. Use <see cref="Accessor.As{TFact}" /> to read it with its class.</summary>
    public Accessor Fact { get; }

    /// <summary>The job that output this version, or null if the host recorded it or a user entered it.</summary>
    public LineageJob? MadeBy { get; internal set; }

    /// <summary>Whether a user entered it.</summary>
    public bool IsManual { get; }

    /// <summary>Names the fact by its kind and key, such as <c>Page(ion.pdf, 2)</c>.</summary>
    public override string ToString()
    {
        var row = Fact.RequireAlive();
        return row.FormatWithKey(row.Kind.Name);
    }
}

/// <summary>A job of a lineage.</summary>
public sealed class LineageJob
{
    internal LineageJob(JobReference job, AttemptId attempt, IReadOnlyList<LineageRead> reads)
    {
        Job = job;
        Attempt = attempt;
        Reads = reads;
    }

    /// <summary>Names the job.</summary>
    public JobReference Job { get; }

    /// <summary>The attempt that made the facts.</summary>
    public AttemptId Attempt { get; }

    /// <summary>What it read: one item for each input of the rule.</summary>
    public IReadOnlyList<LineageRead> Reads { get; }

    /// <inheritdoc />
    public override string ToString() => Job.ToString();
}

/// <summary>What a job of a lineage read for one of its inputs.</summary>
public sealed class LineageRead
{
    internal LineageRead(string input, IReadOnlyList<LineageFact> facts)
    {
        Input = input;
        Facts = facts;
    }

    /// <summary>The name of the input, such as <c>Pages</c>.</summary>
    public string Input { get; }

    /// <summary>The facts that it found, or none.</summary>
    public IReadOnlyList<LineageFact> Facts { get; }

    /// <inheritdoc />
    public override string ToString() => $"{Input}: {string.Join(separator: ", ", Facts)}";
}
