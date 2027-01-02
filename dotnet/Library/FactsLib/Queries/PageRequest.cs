using FactsLib.Native;

namespace FactsLib;

/// <summary>A function of the engine that reads the next page of a query.</summary>
#pragma warning disable CR1000 // The engine decides the parameters.
internal delegate FactsErrorCode ReadNextPage<THandle>(
    QueryHandle query,
    uint maxRows,
    NativeCancel cancel,
    out THandle page,
    out NativeError error)
    where THandle : MemoryHandle;
#pragma warning restore CR1000

/// <summary>A function of the engine that counts the results in a page.</summary>
internal delegate FactsErrorCode CountResults<in THandle>(THandle page, out uint count) where THandle : MemoryHandle;

/// <summary>A function of the engine that returns the facts that the results in a page refer to.</summary>
internal delegate FactsErrorCode GetPageFacts<in THandle>(THandle page, out nint facts) where THandle : MemoryHandle;

/// <summary>The functions of the engine for one type of page.</summary>
internal sealed record PageFunctions<THandle>(
    ReadNextPage<THandle> ReadNext,
    CountResults<THandle> Count,
    GetPageFacts<THandle> GetFacts)
    where THandle : MemoryHandle;

/// <summary>A call that reads the next page of an open query.</summary>
/// <param name="query">The query.</param>
/// <param name="owner">What the host disposes when it no longer reads the page.</param>
/// <param name="cancel">Stops the call.</param>
/// <param name="ct">What <paramref name="cancel" /> was made from.</param>
internal readonly struct PageRequest(QueryHandle query, IDataOwner owner, NativeCancel cancel, CancellationToken ct)
{
    private const uint PageSize = 256;

    internal IDataOwner Owner { get; } = owner;

    /// <summary>Returns null after the last page.</summary>
    internal THandle? Read<THandle>(ReadNextPage<THandle> readNext) where THandle : MemoryHandle
    {
        var code = readNext(
            query,
            maxRows: PageSize,
            cancel,
            out var page,
            out var error);
        NativeCall.ThrowIfError(code, in error, ct);
        if (page.IsInvalid)
        {
            page.Dispose();
            return null;
        }
        return page;
    }

    /// <inheritdoc cref="Read{THandle}(ReadNextPage{THandle})" />
    internal NativePage<THandle>? Read<THandle>(PageFunctions<THandle> functions) where THandle : MemoryHandle
    {
        if (Read(functions.ReadNext) is not { } handle)
        {
            return null;
        }
        var countCode = functions.Count(handle, out var count);
        NativeCall.ThrowIfErrorCode(countCode);
        var factsCode = functions.GetFacts(handle, out var facts);
        NativeCall.ThrowIfErrorCode(factsCode);
        var data = new NativeData(facts, Owner, handle);
        return new NativePage<THandle>(handle, data, count);
    }
}

/// <summary>A page whose results are not just facts.</summary>
/// <param name="handle">The page in native memory.</param>
/// <param name="facts">The facts that the results refer to.</param>
/// <param name="count">How many results there are.</param>
internal sealed class NativePage<THandle>(THandle handle, NativeData facts, uint count) where THandle : MemoryHandle
{
    internal NativeData Facts { get; } = facts;

    internal uint Count { get; } = count;

    /// <summary>
    /// Returns the page to read a result. After reading the texts of the result, the caller must call
    /// <see cref="GC.KeepAlive" />, as <see cref="NativeData.ToText" /> does.
    /// </summary>
    internal THandle Get()
    {
        Facts.CheckAlive();
        return handle;
    }
}
