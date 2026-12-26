using System.Diagnostics;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text;

// The errors are large and almost never set, so do not clear them before each call.
[module: SkipLocalsInit]

namespace FactsLib.Native;

internal enum FactsErrorCode : uint
{
    Ok = 0,
    InvalidArgument = 0x00010001,
    InvalidHandle = 0x00010002,
    InvalidDeclaration = 0x00010003,
    InvalidValue = 0x00010004,
    AlreadySaved = 0x00010005,
    NeedsMigration = 0x00010006,
    CallsRunning = 0x00010007,
    OutOfOrder = 0x00010008,
    SqliteAlreadyChosen = 0x00020001,
    PartitionNotFound = 0x00020002,
    PartitionExists = 0x00020003,
    MigrationRefused = 0x00020004,
    RunAlreadyOpen = 0x00020005,
    JobNotFound = 0x00020006,
    SqliteTooOld = 0x00030001,
    Database = 0x00030002,
    DatabaseBusy = 0x00030003,
    DamagedData = 0x00030004,
    InputFile = 0x00030005,
    EngineFile = 0x00030006,
    Cancelled = 0x00050001,
    Internal = 0x00FF0001,
}

/// <summary><c>FactsError</c> in facts.h. It means something only together with its code.</summary>
[StructLayout(LayoutKind.Sequential)]
internal struct NativeError
{
    internal const int DetailSize = 424;

    internal NativeText Message;
    internal NativeErrorData Data;
    internal nuint DetailLength;
    internal NativeDetail Detail;

    internal readonly Exception ToException(FactsErrorCode code)
    {
        if (code is FactsErrorCode.InputFile or FactsErrorCode.EngineFile)
        {
            return NewFileException(code);
        }
        var message = FormatMessage();
        return code switch
        {
            FactsErrorCode.Ok => throw new UnreachableException(),
            FactsErrorCode.InvalidArgument => new ArgumentException(message),
            FactsErrorCode.InvalidHandle => new ObjectDisposedException(
                objectName: null,
                message: message),
            FactsErrorCode.InvalidDeclaration => new ArgumentException(message),
            FactsErrorCode.InvalidValue => new ArgumentException(message),
            FactsErrorCode.AlreadySaved => new InvalidOperationException(message),
            FactsErrorCode.NeedsMigration => new InvalidOperationException(message),
            FactsErrorCode.CallsRunning => new InvalidOperationException(message),
            FactsErrorCode.OutOfOrder => new InvalidOperationException(message),
            FactsErrorCode.SqliteAlreadyChosen => new InvalidOperationException(message),
            FactsErrorCode.PartitionNotFound => new PartitionNotFoundException(message),
            FactsErrorCode.PartitionExists => new PartitionExistsException(message),
            FactsErrorCode.MigrationRefused => new MigrationRefusedException(message),
            FactsErrorCode.RunAlreadyOpen => new RunAlreadyOpenException(message, Data.RunAlreadyOpen.Run),
            // Only a save returns this, and it knows the rule.
            FactsErrorCode.JobNotFound => new EngineBugException(message),
            FactsErrorCode.SqliteTooOld => new SqliteTooOldException(
                message,
                found: Data.SqliteTooOld.Found,
                required: Data.SqliteTooOld.Required),
            FactsErrorCode.Database => new DatabaseException(message, Data.Database.SqliteErrorCode),
            FactsErrorCode.DatabaseBusy => new DatabaseException(message, sqliteErrorCode: 0),
            FactsErrorCode.DamagedData => new DamagedDataException(message),
            FactsErrorCode.Cancelled => new OperationCanceledException(message),
            FactsErrorCode.Internal => new EngineBugException(message),
            _ => new UnknownErrorCodeException(message, (uint) code),
        };
    }

    private readonly string GetDetail()
    {
        if (DetailLength == 0)
        {
            return string.Empty;
        }
        ReadOnlySpan<byte> detail = Detail;
        return Encoding.UTF8.GetString(detail[..checked((int) DetailLength)]);
    }

    internal readonly string FormatMessage()
    {
        return AddDetail(GetDetail());
    }

    private readonly string AddDetail(string detail)
    {
        var message = Message.ToString();
        if (detail.Length == 0)
        {
            return message;
        }
        return $"{message}: {detail}";
    }

    private readonly Exception NewFileException(FactsErrorCode code)
    {
        var path = GetDetail();
        var message = AddDetail(path);
        var osErrorCode = Data.File.GetOsErrorCode();
        if (osErrorCode is { } reported)
        {
            message = $"{message}: {Marshal.GetPInvokeErrorMessage(reported)}";
        }
        if (code == FactsErrorCode.InputFile)
        {
            return new InputFileException(message: message, path: path, osErrorCode);
        }
        return new EngineFileException(message: message, path: path, osErrorCode);
    }
}

[InlineArray(NativeError.DetailSize)]
internal struct NativeDetail
{
    private byte _first;
}

/// <summary><c>FactsErrorData</c> in facts.h. The returned code tells which member is set.</summary>
[StructLayout(LayoutKind.Explicit, Size = 64)]
internal struct NativeErrorData
{
    [FieldOffset(0)]
    internal NativeSqliteTooOld SqliteTooOld;

    [FieldOffset(0)]
    internal NativeDatabaseError Database;

    [FieldOffset(0)]
    internal NativeRunAlreadyOpen RunAlreadyOpen;

    [FieldOffset(0)]
    internal NativeJobNotFound JobNotFound;

    [FieldOffset(0)]
    internal NativeFileError File;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeJobNotFound
{
    internal NativeRuleId Rule;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeFileError
{
    /// <summary>0 if the operating system reported none.</summary>
    private int _osErrorCode;

    internal readonly int? GetOsErrorCode() => _osErrorCode == 0 ? null : _osErrorCode;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeRunAlreadyOpen
{
    internal RunId Run;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeSqliteTooOld
{
    internal SqliteVersion Found;
    internal SqliteVersion Required;
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeDatabaseError
{
    internal int SqliteErrorCode;
}

/// <summary><c>FactsText</c> in facts.h.</summary>
[StructLayout(LayoutKind.Sequential)]
internal unsafe struct NativeText
{
    internal byte* Data;
    internal nuint Length;

    internal static NativeText FromBytes(byte* data, int length)
    {
        return new NativeText
        {
            Data = length == 0 ? null : data,
            Length = (nuint) length,
        };
    }

    internal static NativeText Empty => default;

    internal readonly ReadOnlySpan<byte> AsSpan() =>
        Length == 0 ? ReadOnlySpan<byte>.Empty : new ReadOnlySpan<byte>(Data, checked((int) Length));

    public override readonly string ToString() =>
        Length == 0 ? string.Empty : Encoding.UTF8.GetString(AsSpan());
}
