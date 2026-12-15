using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Data.Sqlite;

internal static partial class NativeEngine
{
    private static string? _libPath;

    public static void ConfigureLibraryPath(string path)
    {
        _libPath = path;
        NativeLibrary.SetDllImportResolver(typeof(NativeEngine).Assembly, (name, _, _) =>
        {
            if (name == "facts_spike_engine" && _libPath is not null)
            {
                return NativeLibrary.Load(_libPath);
            }
            return IntPtr.Zero;
        });
    }

    [LibraryImport("facts_spike_engine")]
    public static partial int facts_init_bundled();

    [LibraryImport("facts_spike_engine")]
    public static partial int facts_sqlite_mode();

    [LibraryImport("facts_spike_engine")]
    public static unsafe partial int facts_sqlite_version(byte* buf, int cap);

    [LibraryImport("facts_spike_engine", StringMarshalling = StringMarshalling.Utf8)]
    public static partial int facts_sqlite_has_compile_option(string opt);

    [LibraryImport("facts_spike_engine", StringMarshalling = StringMarshalling.Utf8)]
    public static partial int facts_engine_smoke_test(string dbPath, long input, out long outValue);

    public static unsafe string GetSqliteVersion()
    {
        Span<byte> buf = stackalloc byte[64];
        fixed (byte* ptr = buf)
        {
            int len = facts_sqlite_version(ptr, buf.Length);
            if (len < 0)
            {
                throw new InvalidOperationException($"facts_sqlite_version failed: {len}");
            }
            return Encoding.UTF8.GetString(buf[..len]);
        }
    }
}

internal static class Program
{
    private static int Main(string[] args)
    {
        if (args.Length < 2)
        {
            Console.Error.WriteLine("Usage: HostSpike <host|bundled> <path-to-libfacts_spike_engine.so>");
            return 1;
        }

        string mode = args[0];
        string enginePath = Path.GetFullPath(args[1]);
        NativeEngine.ConfigureLibraryPath(enginePath);

        string dbPath = Path.Combine(
            Path.GetTempPath(),
            $"facts_spike_{mode}_{Environment.ProcessId}.db");
        CleanupDb(dbPath);

        try
        {
            return mode switch
            {
                "host" => RunHostSuppliedTest(enginePath, dbPath),
                "bundled" => RunBundledTest(dbPath),
                _ => throw new ArgumentException($"Unknown mode: {mode}")
            };
        }
        finally
        {
            CleanupDb(dbPath);
        }
    }

    private static int RunHostSuppliedTest(string enginePath, string dbPath)
    {
        // 1. Supply sqlite3_api_routines via LoadExtension on an ephemeral :memory: connection.
        string hostSqliteVersion;
        using (var initConn = new SqliteConnection("Data Source=:memory:"))
        {
            initConn.Open();
            using var verCmd = initConn.CreateCommand();
            verCmd.CommandText = "SELECT sqlite_version();";
            hostSqliteVersion = (string)verCmd.ExecuteScalar()!;

            // Verify whether LoadExtension works directly (Microsoft.Data.Sqlite enables it)
            // or requires EnableExtensions() first.
            initConn.LoadExtension(enginePath, "sqlite3_facts_init");
        }
        // initConn is now closed & disposed; SQLITE_OK_LOAD_PERMANENTLY keeps the table valid.

        int engineMode = NativeEngine.facts_sqlite_mode();
        string engineSqliteVersion = NativeEngine.GetSqliteVersion();
        int hasMath = NativeEngine.facts_sqlite_has_compile_option("ENABLE_MATH_FUNCTIONS");
        Console.WriteLine($"[host] Host e_sqlite3 version: {hostSqliteVersion}");
        Console.WriteLine($"[host] Engine mode={engineMode}, engine SQLite version={engineSqliteVersion}, ENABLE_MATH_FUNCTIONS={hasMath}");

        if (engineMode != 2)
        {
            throw new Exception($"Expected mode 2 (host-supplied), got {engineMode}");
        }
        if (engineSqliteVersion != hostSqliteVersion)
        {
            throw new Exception($"Version mismatch: host={hostSqliteVersion}, engine={engineSqliteVersion}");
        }
        if (hasMath != 1)
        {
            throw new Exception($"Expected ENABLE_MATH_FUNCTIONS=1 from host e_sqlite3, got {hasMath}");
        }

        // Guard check: attempting bundled init after host init must be rejected.
        int bundledAfterHost = NativeEngine.facts_init_bundled();
        if (bundledAfterHost != -2)
        {
            throw new Exception($"Expected -2 when calling facts_init_bundled after host init, got {bundledAfterHost}");
        }

        // 2. Open the file DB from .NET in WAL mode and write rows.
        using var dotnetConn = new SqliteConnection($"Data Source={dbPath}");
        dotnetConn.Open();
        using (var setup = dotnetConn.CreateCommand())
        {
            setup.CommandText = """
                PRAGMA journal_mode=WAL;
                PRAGMA busy_timeout=5000;
                CREATE TABLE host_notes (id INTEGER PRIMARY KEY AUTOINCREMENT, note TEXT NOT NULL, num INTEGER NOT NULL);
                INSERT INTO host_notes (note, num) VALUES ('dotnet-1', 10), ('dotnet-2', 15);
                """;
            setup.ExecuteNonQuery();
        }

        // 3. While .NET keeps its WAL connection open, Rust opens its OWN connection,
        // creates rust_facts, registers scalar fn facts_double, writes 42, reads host_notes (sum=25).
        int rc1 = NativeEngine.facts_engine_smoke_test(dbPath, 21, out long rustOut1);
        if (rc1 != 0 || rustOut1 != 67)
        {
            throw new Exception($"Smoke test 1 failed: rc={rc1}, out={rustOut1} (expected 67)");
        }

        // 4. .NET writes more and reads what Rust wrote on the same WAL database.
        using (var insertMore = dotnetConn.CreateCommand())
        {
            insertMore.CommandText = "INSERT INTO host_notes (note, num) VALUES ('dotnet-3', 5);";
            insertMore.ExecuteNonQuery();
        }

        int rc2 = NativeEngine.facts_engine_smoke_test(dbPath, 100, out long rustOut2);
        if (rc2 != 0 || rustOut2 != 230)
        {
            throw new Exception($"Smoke test 2 failed: rc={rc2}, out={rustOut2} (expected 230)");
        }

        using var readRust = dotnetConn.CreateCommand();
        readRust.CommandText = "SELECT GROUP_CONCAT(val || ':' || label, ',') FROM rust_facts;";
        string rustRows = (string)readRust.ExecuteScalar()!;
        Console.WriteLine($"[host] .NET observed rust_facts: {rustRows}");
        if (rustRows != "42:from_rust,200:from_rust")
        {
            throw new Exception($"Unexpected rust_facts rows: {rustRows}");
        }

        Console.WriteLine("[host] PASS: .NET and Rust shared host e_sqlite3 in WAL mode without errors.");
        return 0;
    }

    private static int RunBundledTest(string dbPath)
    {
        int rcInit = NativeEngine.facts_init_bundled();
        if (rcInit != 0)
        {
            throw new Exception($"facts_init_bundled failed: {rcInit}");
        }

        int engineMode = NativeEngine.facts_sqlite_mode();
        string engineSqliteVersion = NativeEngine.GetSqliteVersion();
        int hasMath = NativeEngine.facts_sqlite_has_compile_option("ENABLE_MATH_FUNCTIONS");
        Console.WriteLine($"[bundled] Engine mode={engineMode}, engine SQLite version={engineSqliteVersion}, ENABLE_MATH_FUNCTIONS={hasMath}");

        if (engineMode != 1)
        {
            throw new Exception($"Expected mode 1 (bundled), got {engineMode}");
        }
        if (hasMath != 0)
        {
            throw new Exception($"Expected ENABLE_MATH_FUNCTIONS=0 from bundled SQLite, got {hasMath}");
        }

        int rc = NativeEngine.facts_engine_smoke_test(dbPath, 21, out long rustOut);
        if (rc != 0 || rustOut != 42)
        {
            throw new Exception($"Bundled smoke test failed: rc={rc}, out={rustOut}");
        }

        Console.WriteLine($"[bundled] PASS: Same binary ran in bundled SQLite mode (out={rustOut}).");
        return 0;
    }

    private static void CleanupDb(string dbPath)
    {
        foreach (string suffix in new[] { "", "-wal", "-shm", "-journal" })
        {
            string p = dbPath + suffix;
            if (File.Exists(p))
            {
                File.Delete(p);
            }
        }
    }
}
