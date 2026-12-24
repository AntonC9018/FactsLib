namespace FactsLib;

/// <summary>An error of the engine. Each kind of error has its own class.</summary>
public abstract class FactsException : Exception
{
    private protected FactsException(string message)
        : base(message)
    {
    }
}

/// <summary>The requested partition does not exist.</summary>
public sealed class PartitionNotFoundException : FactsException
{
    internal PartitionNotFoundException(string message)
        : base(message)
    {
    }
}

/// <summary>A partition with that key already exists.</summary>
public sealed class PartitionExistsException : FactsException
{
    internal PartitionExistsException(string message)
        : base(message)
    {
    }
}

/// <summary>The saved schema cannot be migrated automatically to the requested schema.</summary>
public sealed class MigrationRefusedException : FactsException
{
    internal MigrationRefusedException(string message)
        : base(message)
    {
    }
}

/// <summary>The partition has a run that is still open, and it can have only one at a time.</summary>
public sealed class RunAlreadyOpenException : FactsException
{
    internal RunAlreadyOpenException(string message, RunId run)
        : base(message)
    {
        Run = run;
    }

    /// <summary>The run that is open.</summary>
    public RunId Run { get; }
}

/// <summary>A job was asked to run again, but it does not exist, because its anchor is not a current fact.</summary>
public sealed class JobNotFoundException : FactsException
{
    internal JobNotFoundException(IRule rule)
        : base($"A job of rule '{rule.Name}' was requested to run again, but its anchor fact is not current.")
    {
        Rule = rule;
    }

    /// <summary>The rule of the job.</summary>
    public IRule Rule { get; }
}

/// <summary>
/// A SQLite operation failed, the database was busy, or it cannot be used with these options or
/// declarations.
/// </summary>
public sealed class DatabaseException : FactsException
{
    internal DatabaseException(string message, int sqliteErrorCode)
        : base(message)
    {
        SqliteErrorCode = sqliteErrorCode;
    }

    /// <summary>The SQLite result code, or 0 when none was reported.</summary>
    public int SqliteErrorCode { get; }
}

/// <summary>Stored database contents failed integrity or format checks.</summary>
public sealed class DamagedDataException : FactsException
{
    internal DamagedDataException(string message)
        : base(message)
    {
    }
}

/// <summary>
/// A stored value does not fit the C# type of its property, for example after the property changed from
/// <c>long</c> to <c>int</c>. The data itself is not damaged.
/// </summary>
public sealed class ValueDoesNotFitException : FactsException
{
    internal ValueDoesNotFitException(string message)
        : base(message)
    {
    }
}

/// <summary>
/// A text has an unpaired surrogate, so it is not valid Unicode and cannot be stored as UTF-8. Windows
/// allows such file names.
/// </summary>
public sealed class InvalidTextException : FactsException
{
    internal InvalidTextException(string message)
        : base(message)
    {
    }
}

/// <summary>An input file could not be read or its folder was not configured.</summary>
public sealed class InputFileException : FactsException
{
    internal InputFileException(string message, string path, int? osErrorCode)
        : base(message)
    {
        Path = path;
        OsErrorCode = osErrorCode;
    }

    /// <summary>The path or folder name that failed.</summary>
    public string Path { get; }

    /// <summary>
    /// The error code of the operating system, such as "permission denied": <c>errno</c> on Linux, a Win32 error
    /// code on Windows. Null if it reported none, for example because the folder was not configured.
    /// </summary>
    public int? OsErrorCode { get; }
}

/// <summary>
/// A file in the folder that the engine keeps next to the database could not be used, for example because the
/// folder is read-only or the disk is full.
/// </summary>
public sealed class EngineFileException : FactsException
{
    internal EngineFileException(string message, string path, int? osErrorCode)
        : base(message)
    {
        Path = path;
        OsErrorCode = osErrorCode;
    }

    /// <summary>The path of the file.</summary>
    public string Path { get; }

    /// <summary>
    /// The error code of the operating system, such as "permission denied": <c>errno</c> on Linux, a Win32 error
    /// code on Windows. Null if it reported none.
    /// </summary>
    public int? OsErrorCode { get; }
}

/// <summary>
/// The SQLite of this program is too old for the engine. The engine then refuses every SQLite until
/// the process ends.
/// </summary>
public sealed class SqliteTooOldException : FactsException
{
    internal SqliteTooOldException(string message, SqliteVersion found, SqliteVersion required)
        : base($"{message}: it is {found}, but {required} or later is needed")
    {
        Found = found;
        Required = required;
    }

    /// <summary>The version of the SQLite that was refused.</summary>
    public SqliteVersion Found { get; }

    /// <summary>The oldest version that the engine can use.</summary>
    public SqliteVersion Required { get; }
}

/// <summary>A bug in the engine. Please report it with the message.</summary>
public sealed class EngineBugException : FactsException
{
    internal EngineBugException(string message)
        : base(message)
    {
    }
}

/// <summary>
/// The engine returned an error that this version of the C# code does not know, so the two do not
/// belong together.
/// </summary>
public sealed class UnknownErrorCodeException : FactsException
{
    internal UnknownErrorCodeException(string message, uint code)
        : base($"Unknown error 0x{code:X8}: {message}")
    {
        Code = code;
    }

    /// <summary>The unknown code.</summary>
    public uint Code { get; }
}
