using FactsLib.Native;

namespace FactsLib;

/// <summary>Controls whether opening a database creates a missing file.</summary>
public enum DatabaseMode
{
    /// <summary>Open an existing database, or create it if missing.</summary>
    OpenOrCreate = 0,

    /// <summary>Open an existing database, or fail if it does not exist.</summary>
    OpenExisting = 1,
}

/// <summary>The database that <see cref="FactsBuilder" /> opens, and how.</summary>
/// <remarks>Not a record, because printing one would show the password.</remarks>
public readonly struct DatabaseOptions
{
    internal static readonly TimeSpan MaxBusyTimeout = TimeSpan.FromMilliseconds(int.MaxValue);

    /// <summary>Creates options with the default values.</summary>
    public DatabaseOptions()
    {
    }

    /// <summary>The path of the database file, or <c>:memory:</c>.</summary>
    public required string Path { get; init; }

    /// <summary>Whether to create a missing database file.</summary>
    public DatabaseMode Mode { get; init; } = DatabaseMode.OpenOrCreate;

    /// <summary>
    /// How long to wait for locks of other connections, at most <see cref="int.MaxValue" /> milliseconds.
    /// Rounded up to whole milliseconds.
    /// </summary>
    public TimeSpan BusyTimeout { get; init; } = TimeSpan.FromSeconds(30);

    /// <summary>The name of the SQLite VFS, or <c>null</c> or empty for SQLite's default.</summary>
    public string? Vfs { get; init; }

    /// <summary>
    /// The folder for the files that jobs and change sets write, or <c>null</c> for the folder next to the database,
    /// which has the name of the database with <c>.facts</c> added. It is not saved, so set it every time. A database
    /// in memory cannot have one: its files are in a temporary folder.
    /// </summary>
    public string? FilesFolder { get; init; }

    /// <summary>Must be <c>null</c> or empty: databases with a password are not supported yet.</summary>
    public string? Password { get; init; }

    /// <summary>
    /// For tests: shuffles every set that a job reads, the same way each time for the same seed. 0 gives sets in an
    /// arbitrary order.
    /// </summary>
    public ulong ShuffleSeed { get; init; }

    internal FactsOpenMode NativeMode
    {
        get
        {
            return Mode switch
            {
                DatabaseMode.OpenOrCreate => FactsOpenMode.OpenOrCreate,
                DatabaseMode.OpenExisting => FactsOpenMode.OpenExisting,
                _ => throw new ArgumentOutOfRangeException(
                    paramName: nameof(Mode),
                    message: "Unknown database mode."),
            };
        }
    }

    internal uint BusyTimeoutMs
    {
        get
        {
            if (BusyTimeout < TimeSpan.Zero || BusyTimeout > MaxBusyTimeout)
            {
                throw new ArgumentOutOfRangeException(
                    paramName: nameof(BusyTimeout),
                    message: "The busy timeout must be between 0 and int.MaxValue milliseconds.");
            }
            return (uint) Math.Ceiling(BusyTimeout.TotalMilliseconds);
        }
    }
}
