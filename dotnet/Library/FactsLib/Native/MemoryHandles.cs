using Microsoft.Win32.SafeHandles;

namespace FactsLib.Native;

/// <summary>
/// Memory that the engine allocated, which is freed once nothing refers to it. It is not something open in the
/// engine, so freeing it works at any time.
/// </summary>
internal abstract class MemoryHandle() : SafeHandleZeroOrMinusOneIsInvalid(ownsHandle: true)
{
    protected abstract void Free(nint memory);

    protected override bool ReleaseHandle()
    {
        Free(handle);
        return true;
    }
}

/// <summary>A page of a query on facts.</summary>
internal sealed class FactsHandle : MemoryHandle
{
    protected override void Free(nint memory) => NativeMethods.DataFree(memory);
}

/// <summary>The jobs of a chunk, and what they read.</summary>
internal sealed class ClaimedJobsHandle : MemoryHandle
{
    protected override void Free(nint memory) => NativeMethods.ClaimedJobsFree(memory);
}

internal sealed class PublishResultHandle : MemoryHandle
{
    protected override void Free(nint memory) => NativeMethods.PublishResultFree(memory);
}

internal sealed class DeletedFilesHandle : MemoryHandle
{
    protected override void Free(nint memory) => NativeMethods.DeletedFilesFree(memory);
}

internal sealed class ManualEntryPageHandle : MemoryHandle
{
    protected override void Free(nint memory) => NativeMethods.ManualEntryPageFree(memory);
}

internal sealed class OutdatedManualEntryPageHandle : MemoryHandle
{
    protected override void Free(nint memory) => NativeMethods.OutdatedManualEntryPageFree(memory);
}

internal sealed class CollisionPageHandle : MemoryHandle
{
    protected override void Free(nint memory) => NativeMethods.CollisionPageFree(memory);
}

internal sealed class ChangedFilePageHandle : MemoryHandle
{
    protected override void Free(nint memory) => NativeMethods.ChangedFilePageFree(memory);
}

internal sealed class JobPageHandle : MemoryHandle
{
    protected override void Free(nint memory) => NativeMethods.JobPageFree(memory);
}

internal sealed class AttemptPageHandle : MemoryHandle
{
    protected override void Free(nint memory) => NativeMethods.AttemptPageFree(memory);
}

internal sealed class RunPageHandle : MemoryHandle
{
    protected override void Free(nint memory) => NativeMethods.RunPageFree(memory);
}

internal sealed class LineageHandle : MemoryHandle
{
    protected override void Free(nint memory) => NativeMethods.LineageFree(memory);
}
