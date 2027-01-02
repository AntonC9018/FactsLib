using FactsLib.Native;

namespace FactsLib;

/// <summary>A page of collisions.</summary>
internal sealed class CollisionPage(NativePage<CollisionPageHandle> page, KindSchema kind) : FactPage(page.Facts, kind)
{
    private static readonly PageFunctions<CollisionPageHandle> Functions = new(
        NativeMethods.QueryNextCollisions,
        NativeMethods.CollisionPageCount,
        NativeMethods.CollisionPageFacts);

    internal override uint Count => page.Count;

    internal static CollisionPage? Read(PageRequest request, KindSchema kind) =>
        request.Read(Functions) is { } page ? new CollisionPage(page, kind) : null;

    internal NativeCollision ReadCollision(uint index)
    {
        var code = NativeMethods.GetCollision(page.Get(), index, out var collision);
        NativeCall.ThrowIfErrorCode(code);
        return collision;
    }

    internal NativeCandidate ReadCandidate(uint collision, uint index)
    {
        var code = NativeMethods.GetCandidate(page.Get(), collision: collision, index: index, out var candidate);
        NativeCall.ThrowIfErrorCode(code);
        return candidate;
    }
}
