using FactsLib.Native;

namespace FactsLib;

/// <summary>Finds facts in native memory that has a row set for the facts or keys of each kind.</summary>
internal sealed class RowSets
{
    private readonly NativeData _data;
    private readonly SchemaModel _schema;
    /// <summary>Two readers can both create the same one, which does not matter.</summary>
    private readonly DataPage?[] _pages;

    internal RowSets(NativeData data, SchemaModel schema)
    {
        _data = data;
        _schema = schema;
        var code = NativeMethods.RowSetCount(data.Get(), out var count);
        GC.KeepAlive(data);
        NativeCall.ThrowIfErrorCode(code);
        _pages = new DataPage?[count];
    }

    internal uint Count => (uint) _pages.Length;

    /// <summary>Finds a fact in a row set that has whole facts.</summary>
    internal RowLocation GetFact(NativeRow row) => new(GetPage(row.RowSet, hasOnlyKeys: false), row.Row);

    /// <summary>Finds the key of a fact in a row set that has only keys.</summary>
    internal RowLocation GetKey(NativeRow row) => new(GetPage(row.RowSet, hasOnlyKeys: true), row.Row);

    /// <summary>Names a job whose key is in a row set that has only keys.</summary>
    internal JobReference GetJob(in NativeJobReference job)
    {
        var rule = _schema.GetRule(job.Rule);
        Accessor? key = job.HasKey ? GetKey(job.Key).ToFact() : null;
        return new JobReference(rule.Rule, key);
    }

    /// <param name="rowSet">Which row set.</param>
    /// <param name="hasOnlyKeys">Whether it has only keys, which is the same for every caller.</param>
    internal DataPage GetPage(uint rowSet, bool hasOnlyKeys)
    {
        ref var page = ref _pages[rowSet];
        page ??= NewPage(rowSet, hasOnlyKeys);
        return page;
    }

    private DataPage NewPage(uint rowSet, bool hasOnlyKeys)
    {
        var code = NativeMethods.RowSetKind(_data.Get(), rowSet: rowSet, out var kind);
        GC.KeepAlive(_data);
        NativeCall.ThrowIfErrorCode(code);
        var schema = _schema.Kinds[checked((int) kind.Number)];
        return new DataPage(_data, rowSet, schema, hasOnlyKeys);
    }
}

/// <summary>A page of facts of several kinds, with a row set for each kind.</summary>
internal sealed class MixedFactsPage
{
    private readonly List<RowSet> _rowSets = [];

    internal MixedFactsPage(NativeData data, SchemaModel schema)
    {
        var rowSets = new RowSets(data, schema);
        for (uint rowSet = 0; rowSet < rowSets.Count; rowSet++)
        {
            var facts = rowSets.GetPage(rowSet, hasOnlyKeys: false);
            _rowSets.Add(new RowSet(Count, facts));
            Count += facts.GetRowCount();
        }
    }

    internal uint Count { get; }

    internal RowLocation Get(uint index)
    {
        var found = _rowSets.FindLast(rowSet => rowSet.Start <= index);
        return new RowLocation(found.Facts, index - found.Start);
    }

    /// <param name="Start">The index of its first fact in the page.</param>
    /// <param name="Facts">The facts, all of one kind.</param>
    private readonly record struct RowSet(uint Start, DataPage Facts);
}
