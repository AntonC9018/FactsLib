using FactsLib.Native;

namespace FactsLib;

/// <summary>
/// A page of query results in native memory. The memory is freed once nothing refers to the page. Disposing the
/// engine only makes reading it an error, so a read needs no lock, and can never find the memory freed.
/// </summary>
internal sealed class DataPage(nint data, KindSchema kindSchema, RunningCalls engineCalls)
{
    /// <summary>Frees the native data.</summary>
    ~DataPage() => NativeMethods.DataFree(data);

    internal KindSchema KindSchema { get; } = kindSchema;

    internal void CheckAlive()
    {
        if (engineCalls.IsClosed)
        {
            throw new ObjectDisposedException("Accessor", "The engine of this accessor was disposed.");
        }
    }

    /// <summary>
    /// Returns the native data. The caller must call <see cref="GC.KeepAlive" /> with this page after reading.
    /// </summary>
    internal nint GetData()
    {
        CheckAlive();
        return data;
    }

    internal uint GetRowCount()
    {
        var code = NativeMethods.RowCount(GetData(), rowSet: 0, count: out var count);
        GC.KeepAlive(this);
        NativeCall.ThrowIfErrorCode(code);
        return count;
    }
}
