using FactsLib.Native;

namespace FactsLib;

/// <summary>A page of results that each have a manual entry.</summary>
internal abstract class EntryPage(NativeData data, KindSchema kind) : FactPage(data, kind)
{
    internal abstract NativeManualEntry ReadEntry(uint index);
}

/// <summary>A page of manual entries.</summary>
internal sealed class ManualEntryPage(NativePage<ManualEntryPageHandle> page, KindSchema kind)
    : EntryPage(page.Facts, kind)
{
    private static readonly PageFunctions<ManualEntryPageHandle> Functions = new(
        NativeMethods.QueryNextManualEntries,
        NativeMethods.ManualEntryPageCount,
        NativeMethods.ManualEntryPageFacts);

    internal override uint Count => page.Count;

    internal static ManualEntryPage? Read(PageRequest request, KindSchema kind) =>
        request.Read(Functions) is { } page ? new ManualEntryPage(page, kind) : null;

    internal override NativeManualEntry ReadEntry(uint index)
    {
        var code = NativeMethods.GetManualEntry(page.Get(), index, out var entry);
        NativeCall.ThrowIfErrorCode(code);
        return entry;
    }
}

/// <summary>A page of manual entries whose jobs output something else now.</summary>
internal sealed class OutdatedManualEntryPage(NativePage<OutdatedManualEntryPageHandle> page, KindSchema kind)
    : EntryPage(page.Facts, kind)
{
    private static readonly PageFunctions<OutdatedManualEntryPageHandle> Functions = new(
        NativeMethods.QueryNextOutdatedManualEntries,
        NativeMethods.OutdatedManualEntryPageCount,
        NativeMethods.OutdatedManualEntryPageFacts);

    internal override uint Count => page.Count;

    internal static OutdatedManualEntryPage? Read(PageRequest request, KindSchema kind) =>
        request.Read(Functions) is { } page ? new OutdatedManualEntryPage(page, kind) : null;

    internal override NativeManualEntry ReadEntry(uint index)
    {
        var outdated = ReadOutdatedEntry(index);
        return outdated.Entry;
    }

    internal NativeOutdatedManualEntry ReadOutdatedEntry(uint index)
    {
        var code = NativeMethods.GetOutdatedManualEntry(page.Get(), index, out var entry);
        NativeCall.ThrowIfErrorCode(code);
        return entry;
    }
}
