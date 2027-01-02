using FactsLib.Native;

namespace FactsLib;

/// <summary>A page of current facts.</summary>
internal sealed class CurrentFactsPage(NativeData data, KindSchema kind) : FactPage(data, kind)
{
    internal override uint Count => Facts.GetRowCount();

    internal static CurrentFactsPage? Read(PageRequest request, KindSchema kind)
    {
        if (request.Read<FactsHandle>(NativeMethods.QueryNextFacts) is not { } handle)
        {
            return null;
        }
        var data = NativeData.From(handle, request.Owner);
        return new CurrentFactsPage(data, kind);
    }
}
