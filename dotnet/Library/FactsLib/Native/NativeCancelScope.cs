namespace FactsLib.Native;

/// <summary>Lets a token of the host stop a call in the engine.</summary>
internal readonly struct NativeCancelScope : IDisposable
{
    private readonly CancellationTokenRegistration _registration;
    internal readonly NativeCancel Handle;

    private NativeCancelScope(NativeCancel handle, CancellationTokenRegistration registration)
    {
        Handle = handle;
        _registration = registration;
    }

    /// <summary>Costs nothing if <paramref name="ct" /> cannot be cancelled.</summary>
    internal static NativeCancelScope Create(CancellationToken ct) =>
        ct.CanBeCanceled ? CreateAlways(ct) : default;

    /// <summary>The call can also be stopped with <see cref="Cancel" />.</summary>
    internal static NativeCancelScope CreateAlways(CancellationToken ct)
    {
        ct.ThrowIfCancellationRequested();
        var code = NativeMethods.CancelCreate(out var handle, out var error);
        if (code != FactsErrorCode.Ok)
        {
            throw error.ToException(code);
        }

        try
        {
            var registration = ct.UnsafeRegister(
                static state =>
                {
                    var cancel = (NativeCancel) state!;
                    _ = NativeMethods.Cancel(cancel, out _);
                },
                handle);
            return new NativeCancelScope(handle, registration);
        }
        catch
        {
            _ = NativeMethods.CancelClose(handle, out _);
            throw;
        }
    }

    /// <summary>Does not wait for the call to stop.</summary>
    internal void Cancel() => _ = NativeMethods.Cancel(Handle, out _);

    public void Dispose()
    {
        if (Handle.Id == 0)
        {
            return;
        }

        _registration.Dispose();
        _ = NativeMethods.CancelClose(Handle, out _);
    }
}

internal static class NativeCall
{
    internal static void ThrowIfError(FactsErrorCode code, in NativeError error) =>
        ThrowIfError(code, in error, CancellationToken.None);

    internal static void ThrowIfError(FactsErrorCode code, in NativeError error, CancellationToken ct)
    {
        if (code == FactsErrorCode.Cancelled)
        {
            throw new OperationCanceledException(error.FormatMessage(), ct);
        }
        if (code != FactsErrorCode.Ok)
        {
            throw error.ToException(code);
        }
    }

    internal static void ThrowIfErrorCode(FactsErrorCode code)
    {
        if (code == FactsErrorCode.Ok)
        {
            return;
        }

        throw code switch
        {
            FactsErrorCode.InvalidArgument => new ArgumentException("Invalid argument passed to the engine."),
            FactsErrorCode.InvalidHandle => new ObjectDisposedException(objectName: null, "Invalid or closed handle."),
            FactsErrorCode.InvalidDeclaration => new ArgumentException("Invalid schema declaration."),
            FactsErrorCode.InvalidValue => new ArgumentException("Invalid value passed to the engine."),
            FactsErrorCode.AlreadySaved => new InvalidOperationException("The change set was already saved."),
            FactsErrorCode.NeedsMigration => new InvalidOperationException("The database needs migration."),
            FactsErrorCode.NeedsFilesFolder => new InvalidOperationException("The files folder is missing."),
            FactsErrorCode.CallsRunning => new InvalidOperationException("Calls were still running."),
            FactsErrorCode.OutOfOrder => new InvalidOperationException("The call is out of order."),
            FactsErrorCode.SqliteAlreadyChosen => new InvalidOperationException("SQLite was already chosen."),
            FactsErrorCode.PartitionNotFound => new PartitionNotFoundException("The partition was not found."),
            FactsErrorCode.PartitionExists => new PartitionExistsException("The partition already exists."),
            FactsErrorCode.MigrationRefused => new MigrationRefusedException("The database schema cannot be migrated."),
            FactsErrorCode.RunAlreadyOpen => new RunAlreadyOpenException("The partition has an open run.", default),
            FactsErrorCode.JobNotFound => new EngineBugException("A job to run again was not found."),
            FactsErrorCode.Database => new DatabaseException("A database error occurred.", 0),
            FactsErrorCode.DatabaseBusy => new DatabaseException("The database is busy.", 0),
            FactsErrorCode.DamagedData => new DamagedDataException("The database data is damaged."),
            FactsErrorCode.InputFile => new InputFileException(
                message: "Could not read input file.",
                path: string.Empty,
                osErrorCode: OptionalOsErrorCode.Null),
            FactsErrorCode.EngineFile => new EngineFileException(
                message: "A file of the engine could not be used.",
                path: string.Empty,
                osErrorCode: OptionalOsErrorCode.Null),
            FactsErrorCode.Cancelled => new OperationCanceledException("The operation was cancelled."),
            FactsErrorCode.Internal => new EngineBugException("A bug in the engine."),
            _ => new UnknownErrorCodeException("Unknown error from the engine.", (uint) code),
        };
    }

    internal static byte[] ToUtf8Bytes(string? value)
    {
        using var utf8 = new Utf8Text(value, stackalloc byte[Utf8Text.ScratchSize]);
        return utf8.Bytes.ToArray();
    }
}
