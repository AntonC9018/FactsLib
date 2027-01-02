using FactsLib.Native;

namespace FactsLib;

/// <summary>A page of results that are each about a fact of one kind, which has a row in the first row set.</summary>
internal abstract class FactPage(NativeData data, KindSchema kind)
{
    private DataPage? _keys;

    internal abstract uint Count { get; }

    /// <summary>The facts of the first row set.</summary>
    internal DataPage Facts { get; } = new(data, rowSet: 0, kind);

    /// <summary>The first row set, if only the keys of its facts are known.</summary>
    internal DataPage Keys => _keys ??= new DataPage(data, rowSet: 0, kind, hasOnlyKeys: true);

    /// <summary>The other row sets.</summary>
    internal RowSets Others { get; } = new(data, kind.OwnerSchema);

    /// <inheritdoc cref="NativeData.ToText" />
    internal string? ToText(NativeText text) => data.ToText(text);
}
