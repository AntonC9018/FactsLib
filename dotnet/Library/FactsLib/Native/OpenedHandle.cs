using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace FactsLib.Native;

/// <summary>
/// Something open in the engine. It is closed when disposed, or else once nothing refers to it.
/// </summary>
internal abstract class OpenedHandle : SafeHandleZeroOrMinusOneIsInvalid
{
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
    protected abstract FactsErrorCode CloseInEngine(nint id, out NativeError error);

    /// <summary>Why closing went wrong, although the handle is closed. Set by <see cref="Dispose" />.</summary>
    internal Exception? CloseError { get; private set; }

    /// <summary>
    /// Refuses new calls at once and waits for the running ones. A plain <see cref="SafeHandle" /> would return
    /// before the handle is closed if a call is running.
    /// </summary>
    protected override void Dispose(bool disposing)
    {
        if (disposing && !IsClosed && !IsInvalid)
        {
            var code = CloseInEngine(handle, out var error);
            SetHandleAsInvalid();
            // The parent may be closed already, and RunningCalls reports the running calls.
            if (code is not (FactsErrorCode.Ok or FactsErrorCode.InvalidHandle or FactsErrorCode.CallsRunning))
            {
                CloseError = error.ToException(code);
            }
        }
        base.Dispose(disposing);
    }

    protected override bool ReleaseHandle()
    {
        _ = CloseInEngine(handle, out _);
        return true;
    }
}

internal sealed class EngineHandle : OpenedHandle
{
    protected override FactsErrorCode CloseInEngine(nint id, out NativeError error) =>
        NativeMethods.Close(id, out error);
}

/// <summary>Closing it closes its queries. Closing its engine closes it.</summary>
internal sealed class PartitionHandle : OpenedHandle
{
    protected override FactsErrorCode CloseInEngine(nint id, out NativeError error) =>
        NativeMethods.PartitionClose(id, out error);
}

internal sealed class QueryHandle : OpenedHandle
{
    protected override FactsErrorCode CloseInEngine(nint id, out NativeError error) =>
        NativeMethods.QueryClose(id, out error);
}

/// <summary>Closing it cancels the run, unless it was finished, and closes its frontiers and its chunk.</summary>
internal sealed class RunHandle : OpenedHandle
{
    protected override FactsErrorCode CloseInEngine(nint id, out NativeError error) =>
        NativeMethods.RunClose(id, out error);
}

/// <summary>A chunk claimed from it stays open when it is closed.</summary>
internal sealed class FrontierHandle : OpenedHandle
{
    protected override FactsErrorCode CloseInEngine(nint id, out NativeError error) =>
        NativeMethods.FrontierClose(id, out error);
}

/// <summary>Closing it saves what was reported about its jobs and cancels the others.</summary>
internal sealed class ChunkHandle : OpenedHandle
{
    protected override FactsErrorCode CloseInEngine(nint id, out NativeError error) =>
        NativeMethods.ChunkClose(id, cancelled: true, out _, out error);

    /// <summary>Saves what was reported about the jobs. The others fail. If this throws, the chunk stays open.</summary>
    internal void Finish()
    {
        var code = NativeMethods.ChunkFinish(this, cancelled: false, out _, out var error);
        NativeCall.ThrowIfError(code, in error);
        SetHandleAsInvalid();
    }
}
