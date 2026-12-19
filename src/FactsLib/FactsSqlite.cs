using FactsLib.Native;

namespace FactsLib;

/// <summary>The SQLite that the engine uses.</summary>
public static class FactsSqlite
{
    /// <summary>
    /// The version of the SQLite that the engine shares with Microsoft.Data.Sqlite.
    /// The first call loads the engine.
    /// </summary>
    /// <exception cref="SqliteTooOldException">This program's SQLite is too old.</exception>
    /// <exception cref="Microsoft.Data.Sqlite.SqliteException">
    /// This program's SQLite could not load the engine.
    /// </exception>
    /// <exception cref="InvalidOperationException">
    /// An import resolver of this program made .NET use two copies of the engine.
    /// </exception>
    /// <exception cref="DllNotFoundException">The file of the engine is missing.</exception>
    public static SqliteVersion GetVersion()
    {
        Engine.ConnectSqlite();
        var code = NativeMethods.SqliteInfo(out _, out var version, out var error);
        if (code != FactsErrorCode.Ok)
        {
            throw error.ToException(code);
        }
        return version;
    }
}
