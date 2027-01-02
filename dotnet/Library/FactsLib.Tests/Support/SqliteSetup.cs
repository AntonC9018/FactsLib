using System.Runtime.CompilerServices;
using SQLitePCL;

namespace FactsLib.Tests;

internal static class SqliteSetup
{
    /// <summary>
    /// SQLite counts the memory that it uses. Each allocation then takes a lock that all databases of the process share,
    /// so tests that run at the same time would wait for each other.
    /// </summary>
    [ModuleInitializer]
    internal static void StopCountingMemory()
    {
        Batteries_V2.Init();
        var result = raw.sqlite3_config(op: raw.SQLITE_CONFIG_MEMSTATUS, val: 0);
        if (result != raw.SQLITE_OK)
        {
            throw new InvalidOperationException("SQLite was already in use.");
        }
    }
}
