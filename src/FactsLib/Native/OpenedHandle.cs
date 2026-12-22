using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace FactsLib.Native;

/// <summary>
/// Something open in the engine. It is closed when disposed, or else once nothing refers to it.
/// </summary>
internal abstract class OpenedHandle : SafeHandleZeroOrMinusOneIsInvalid
{
    private int _closedInEngine;

    protected OpenedHandle()
        : base(ownsHandle: true)
    {
        // The engine's handles have 64 bits, and .NET passes this one as a pointer.
        if (nint.Size != sizeof(ulong))
        {
            throw new PlatformNotSupportedException("FactsLib needs a 64-bit process.");
        }
    }

    /// <summary>Does nothing if the engine that <paramref name="id" /> came from was closed before.</summary>
    protected abstract void CloseInEngine(nint id);

    /// <summary>
    /// Refuses new calls at once and waits for the running ones. A plain <see cref="SafeHandle" /> would return
    /// before the handle is closed if a call is running.
    /// </summary>
    protected override void Dispose(bool disposing)
    {
        if (disposing && !IsInvalid)
        {
            if (ClaimClose())
            {
                try
                {
                    CloseInEngine(handle);
                }
                finally
                {
                    SetHandleAsInvalid();
                }
            }
        }
        base.Dispose(disposing);
    }

    protected override bool ReleaseHandle()
    {
        if (ClaimClose())
        {
            CloseInEngine(handle);
        }
        return true;
    }

    private bool ClaimClose()
    {
        var previous = Interlocked.Exchange(location1: ref _closedInEngine, value: 1);
        return previous == 0;
    }
}

internal sealed class EngineHandle : OpenedHandle
{
    protected override void CloseInEngine(nint id) => _ = NativeMethods.Close(id, out _);
}

/// <summary>Closing it closes its queries. Closing its engine closes it.</summary>
internal sealed class PartitionHandle : OpenedHandle
{
    protected override void CloseInEngine(nint id) => _ = NativeMethods.PartitionClose(id, out _);
}

internal sealed class QueryHandle : OpenedHandle
{
    protected override void CloseInEngine(nint id) => _ = NativeMethods.QueryClose(id, out _);
}
