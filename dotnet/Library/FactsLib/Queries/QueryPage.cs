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
    // One for each kind of anchor. Two readers may both create it, which does not matter.
    private DataPage?[]? _jobKeys;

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
        var rule = kind.OwnerSchema.GetRule(candidate.Rule);
        if (!candidate.HasKey)
        {
            return new JobReference(rule.Rule, key: null);
        }
        var anchor = rule.RequireAnchor().Kind;
        var pages = _jobKeys ??= new DataPage?[kind.OwnerSchema.Kinds.Count];
        ref var page = ref pages[(int) anchor.NativeId.Number];
        page ??= new DataPage(data, candidate.Key.RowSet, anchor, hasOnlyKeys: true);
        var key = new RowLocation(page, candidate.Key.Row);
        return new JobReference(rule.Rule, key.ToFact());
    }
}
