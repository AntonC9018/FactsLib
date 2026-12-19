namespace FactsLib;

/// <summary>An error of the engine. Each kind of error has its own class.</summary>
public abstract class FactsException : Exception
{
    private protected FactsException(string message)
        : base(message)
    {
    }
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
