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

/// <summary>Exists before the query is opened, so that it can be disposed at any time.</summary>
internal sealed class QueryHandle : OpenedHandle
{
    private readonly Lock _gate = new();

    /// <summary>
    /// Takes over an open query. If this was disposed while the query was being opened, closes it and throws.
    /// </summary>
    internal void Open(nint id)
    {
        lock (_gate)
        {
            if (!IsClosed)
            {
                SetHandle(id);
                return;
            }
        }
        _ = CloseInEngine(id, out _);
        throw new ObjectDisposedException(objectName: null, message: "The query result was disposed.");
    }

    protected override void Dispose(bool disposing)
    {
        if (!disposing)
        {
            base.Dispose(disposing);
            return;
        }
        lock (_gate)
        {
            base.Dispose(disposing);
        }
    }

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

/// <summary>
/// A file that a job or change set writes. Unlike the others it is a pointer, so the engine knows nothing of it once
/// it is freed. That deletes the file if it is not complete.
/// </summary>
internal sealed class FileWriterHandle() : SafeHandleZeroOrMinusOneIsInvalid(ownsHandle: true)
{
    /// <summary>Appends to the file. Only one thread can use the handle at a time.</summary>
    internal unsafe void Write(ReadOnlySpan<byte> bytes)
    {
        fixed (byte* ptr = bytes)
        {
            var text = NativeText.FromBytes(ptr, bytes.Length);
            NativeCall.ThrowIfError(NativeMethods.FileWriterWrite(this, text, out var error), in error);
        }
    }

    /// <summary>Forces the file to disk, unless it is complete already.</summary>
    internal FactFile Complete(SchemaModel schema)
    {
        var code = NativeMethods.FileWriterComplete(this, out var file, out var error);
        NativeCall.ThrowIfError(code, in error);
        var data = NativeFileData.From(in file);
        var copy = FactFile.FromNative(in data, schema);
        // The texts are in the writer.
        GC.KeepAlive(this);
        return copy;
    }

    protected override bool ReleaseHandle()
    {
        NativeMethods.FileWriterFree(handle);
        return true;
    }
}

/// <summary>
/// Memory with the result of a publish. It is not something open in the engine, so freeing it works at any time.
/// </summary>
internal sealed class PublishResultHandle() : SafeHandleZeroOrMinusOneIsInvalid(ownsHandle: true)
{
    protected override bool ReleaseHandle()
    {
        NativeMethods.PublishResultFree(handle);
        return true;
    }
}
