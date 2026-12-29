using FactsLib.Native;

namespace FactsLib;

/// <summary>
/// A page of query results. Its first row set has one row for each result, and a report has others with the facts
/// that its results refer to.
/// </summary>
internal sealed class QueryPage(NativeData data, KindSchema kind)
{
    private DataPage? _keys;
    private DataPage? _jobsFacts;
    private readonly JobReferences _jobs = new(data, kind.OwnerSchema);

    /// <summary>The facts of the first row set.</summary>
    internal DataPage Facts { get; } = new(data, rowSet: 0, kind);

    /// <summary>The first row set, if only the keys of its facts are known.</summary>
    internal DataPage Keys => _keys ??= new DataPage(data, rowSet: 0, kind, hasOnlyKeys: true);

    internal uint GetRowCount() => Facts.GetRowCount();

    /// <summary>Finds a fact of the same kind that a job made.</summary>
    internal RowLocation GetJobsFact(NativeRow row)
    {
        if (_jobsFacts is not { } page || page.RowSet != row.RowSet)
        {
            page = new DataPage(data, row.RowSet, kind);
            _jobsFacts = page;
        }
        return new RowLocation(page, row.Row);
    }

    internal NativeManualEntry ReadManualEntry(uint index)
    {
        var code = NativeMethods.GetManualEntry(data.Get(), index, out var entry);
        GC.KeepAlive(this);
        NativeCall.ThrowIfErrorCode(code);
        return entry;
    }

    internal NativeOutdatedManualEntry ReadOutdatedManualEntry(uint index)
    {
        var code = NativeMethods.GetOutdatedManualEntry(data.Get(), index, out var entry);
        GC.KeepAlive(this);
        NativeCall.ThrowIfErrorCode(code);
        return entry;
    }

    internal NativeCollision ReadCollision(uint index)
    {
        var code = NativeMethods.GetCollision(data.Get(), index, out var collision);
        GC.KeepAlive(this);
        NativeCall.ThrowIfErrorCode(code);
        return collision;
    }

    internal NativeCandidate ReadCandidate(uint collision, uint index)
    {
        var code = NativeMethods.GetCandidate(data.Get(), collision: collision, index: index, out var candidate);
        GC.KeepAlive(this);
        NativeCall.ThrowIfErrorCode(code);
        return candidate;
    }

    /// <summary>Names the job that made a candidate.</summary>
    internal JobReference GetJob(in NativeCandidate candidate)
    {
        NativeRow? key = candidate.HasKey ? candidate.Key : null;
        return _jobs.Get(candidate.Rule, key);
    }
}

/// <summary>Names the jobs in a page of results.</summary>
internal sealed class JobReferences(NativeData data, SchemaModel schema)
{
    // One for each kind of anchor. Two readers may both create it, which does not matter.
    private DataPage?[]? _keys;

    /// <param name="ruleId">The rule of the job.</param>
    /// <param name="key">The key of its anchor fact, or null if the rule has no anchor.</param>
    internal JobReference Get(NativeRuleId ruleId, NativeRow? key)
    {
        var rule = schema.GetRule(ruleId);
        if (key is not { } row)
        {
            return new JobReference(rule.Rule, key: null);
        }
        var anchor = rule.RequireAnchor().Kind;
        var pages = _keys ??= new DataPage?[schema.Kinds.Count];
        ref var page = ref pages[(int) anchor.NativeId.Number];
        page ??= new DataPage(data, row.RowSet, anchor, hasOnlyKeys: true);
        var location = new RowLocation(page, row.Row);
        return new JobReference(rule.Rule, location.ToFact());
    }
}

/// <summary>A page of facts of several kinds, with a row set for each kind.</summary>
internal sealed class MixedFactsPage
{
    private readonly List<RowSet> _rowSets = [];

    internal MixedFactsPage(NativeData data, SchemaModel schema)
    {
        var code = NativeMethods.RowSetCount(data.Get(), out var rowSets);
        NativeCall.ThrowIfErrorCode(code);
        for (uint rowSet = 0; rowSet < rowSets; rowSet++)
        {
            var kindCode = NativeMethods.RowSetKind(data.Get(), rowSet: rowSet, out var kind);
            NativeCall.ThrowIfErrorCode(kindCode);
            var facts = new DataPage(data, rowSet, schema.Kinds[(int) kind.Number]);
            _rowSets.Add(new RowSet(Count, facts));
            Count += facts.GetRowCount();
        }
        GC.KeepAlive(data);
    }

    internal uint Count { get; }

    internal RowLocation Get(uint index)
    {
        var found = _rowSets.FindLast(rowSet => rowSet.Start <= index);
        return new RowLocation(found.Facts, index - found.Start);
    }

    /// <summary>Finds a fact by its row set.</summary>
    internal RowLocation Get(NativeRow row) => new(_rowSets[(int) row.RowSet].Facts, row.Row);

    /// <param name="Start">The index of its first fact in the page.</param>
    /// <param name="Facts">The facts, all of one kind.</param>
    private readonly record struct RowSet(uint Start, DataPage Facts);
}
