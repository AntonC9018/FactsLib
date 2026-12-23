using FactsLib.Native;

namespace FactsLib;

/// <summary>
/// Facts in native memory. The memory is freed once nothing refers to it. Disposing the owner only makes reading it
/// an error, so a read needs no lock, and can never find the memory freed.
/// </summary>
/// <param name="data">The memory.</param>
/// <param name="owner">The calls of what the data came from. Reading is an error once it is closed.</param>
internal sealed class NativeData(nint data, RunningCalls owner)
{
    /// <summary>Frees the memory.</summary>
    ~NativeData() => NativeMethods.DataFree(data);

    internal void CheckAlive() => owner.ThrowIfClosed();

    /// <summary>
    /// Returns the memory. The caller must call <see cref="GC.KeepAlive" /> with this object after reading.
    /// </summary>
    internal nint Get()
    {
        CheckAlive();
        return data;
    }
}

/// <summary>Facts of one kind in native memory: a page of query results, or what the jobs of a chunk read.</summary>
internal sealed class DataPage(NativeData data, uint rowSet, KindSchema kindSchema)
{
    internal KindSchema KindSchema { get; } = kindSchema;

    internal uint RowSet { get; } = rowSet;

    internal void CheckAlive() => data.CheckAlive();

    /// <summary>
    /// Returns the native data. The caller must call <see cref="GC.KeepAlive" /> with this page after reading.
    /// </summary>
    internal nint GetData() => data.Get();

    internal uint GetRowCount()
    {
        var code = NativeMethods.RowCount(GetData(), rowSet: RowSet, count: out var count);
        GC.KeepAlive(this);
        NativeCall.ThrowIfErrorCode(code);
        return count;
    }
}
