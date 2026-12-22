using System.Diagnostics;
using System.Runtime.InteropServices;
using Microsoft.Data.Sqlite;

namespace FactsLib.Native;

/// <summary>Loads the engine and makes it use the SQLite of this program.</summary>
internal static class Engine
{
    private const string EntryPoint = "sqlite3_facts_init";

    private static readonly Lock Gate = new();
    private static bool _sqliteConnected;

    internal static void EnsureSqliteConnected()
    {
        var code = NativeMethods.SqliteInfo(out var source, out _, out var error);
        if (code != FactsErrorCode.Ok)
        {
            throw error.ToException(code);
        }
        if (source == SqliteSource.None)
        {
            ConnectSqlite();
        }
    }

    internal static void ConnectSqlite()
    {
        lock (Gate)
        {
            if (_sqliteConnected)
            {
                return;
            }
            LoadIntoSqlite();
            CheckThatCallsReachTheSameEngine();
            _sqliteConnected = true;
        }
    }

    private static void LoadIntoSqlite()
    {
        var path = LoadLibrary();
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

    /// <summary>
    /// .NET asks the import resolvers of the program where the C functions are, but not where the
    /// library is that SQLite loads.
    /// </summary>
    private static void CheckThatCallsReachTheSameEngine()
    {
        var code = NativeMethods.SqliteInfo(out var source, out _, out var error);
        if (code != FactsErrorCode.Ok)
        {
            throw error.ToException(code);
        }
        if (source != SqliteSource.Host)
        {
            throw new InvalidOperationException(
                "An import resolver of this program leads to another copy of the engine");
        }
    }

    /// <summary>
    /// Loads the library from where .NET finds it, and returns its path, which SQLite needs to load
    /// the same file.
    /// </summary>
    private static string LoadLibrary()
    {
        var library = NativeLibrary.Load(
            NativeMethods.Library,
            typeof(Engine).Assembly,
            searchPath: null);
        var address = NativeLibrary.GetExport(library, EntryPoint);
        using var process = Process.GetCurrentProcess();
        foreach (ProcessModule module in process.Modules)
        {
            var offset = address - module.BaseAddress;
            if (offset >= 0 && offset < module.ModuleMemorySize)
            {
                return module.FileName;
            }
        }
        throw new UnreachableException("The loaded library is not among the modules");
    }
}
