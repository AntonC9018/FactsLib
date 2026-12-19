using System.Runtime.InteropServices;
using Microsoft.Data.Sqlite;

namespace FactsLib.Native;

/// <summary>Loads the engine and makes it use the SQLite of this program.</summary>
internal static class Engine
{
    private const string EntryPoint = "sqlite3_facts_init";

    private static readonly Lazy<EngineLibrary> LazyLibrary = new(EngineLibrary.Load);
    private static readonly Lock Gate = new();
    private static bool _sqliteConnected;

    internal static EngineLibrary Library => LazyLibrary.Value;

    internal static void ConnectSqlite()
    {
        lock (Gate)
        {
            if (_sqliteConnected)
            {
                return;
            }
            LoadIntoSqlite();
            _sqliteConnected = true;
        }
    }

    private static void LoadIntoSqlite()
    {
        // SQLite unloads an extension that fails. The engine would then forget why it refused this
        // SQLite, but the handle in Library keeps it loaded.
        var path = Library.Path;
        using var connection = new SqliteConnection("Data Source=:memory:;Pooling=False");
        connection.Open();
        try
        {
            connection.LoadExtension(file: path, proc: EntryPoint);
        }
        catch (SqliteException)
        {
            var code = NativeMethods.SqliteInfo(out _, out _, out var error);
            if (code != FactsErrorCode.Ok)
            {
                throw error.ToException(code);
            }
            throw;
        }
    }
}

/// <summary>The loaded file of the engine.</summary>
internal sealed record EngineLibrary(string Path, nint Handle)
{
    /// <summary>
    /// SQLite needs the path of the file, which .NET does not tell, so this searches the same
    /// folders as .NET.
    /// </summary>
    internal static EngineLibrary Load()
    {
        var name = GetFileName();
        var folders = AppContext.GetData("NATIVE_DLL_SEARCH_DIRECTORIES") as string ?? "";
        var path = folders
            .Split(System.IO.Path.PathSeparator, StringSplitOptions.RemoveEmptyEntries)
            .Append(AppContext.BaseDirectory)
            .Select(folder => System.IO.Path.Combine(folder, name))
            .FirstOrDefault(File.Exists)
            ?? throw new DllNotFoundException("The native library of FactsLib was not found");
        return new EngineLibrary(path, NativeLibrary.Load(path));
    }

    private static string GetFileName()
    {
        if (OperatingSystem.IsWindows())
        {
            return "facts.dll";
        }
        if (OperatingSystem.IsMacOS())
        {
            return "libfacts.dylib";
        }
        return "libfacts.so";
    }
}
