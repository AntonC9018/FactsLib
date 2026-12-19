using System.Runtime.InteropServices;

namespace FactsLib.Native;

/// <summary>
/// The functions of facts.h, which documents them. The error is set only if the result is not Ok.
/// </summary>
internal static partial class NativeMethods
{
    private const string Library = "facts";

    static NativeMethods()
    {
        NativeLibrary.SetDllImportResolver(
            typeof(NativeMethods).Assembly,
            (name, _, _) => name == Library ? Engine.Library.Handle : 0);
    }

    [LibraryImport(Library, EntryPoint = "facts_sqlite_info")]
    internal static partial FactsErrorCode SqliteInfo(
        out SqliteSource source,
        out uint version,
        out NativeError error);

    [LibraryImport(Library, EntryPoint = "facts_use_bundled_sqlite")]
    internal static partial FactsErrorCode UseBundledSqlite(out NativeError error);
}

internal enum SqliteSource : uint
{
    None = 0,
    Bundled = 1,
    Host = 2,
}
