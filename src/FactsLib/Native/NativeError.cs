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
    SqliteAlreadyChosen = 0x00020001,
    SqliteTooOld = 0x00030001,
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
        var message = FormatMessage();
        return code switch
        {
            FactsErrorCode.Ok => throw new UnreachableException(),
            FactsErrorCode.InvalidArgument => new ArgumentException(message),
            FactsErrorCode.SqliteAlreadyChosen => new InvalidOperationException(message),
            FactsErrorCode.SqliteTooOld => new SqliteTooOldException(
                message,
                found: SqliteVersion.FromNumber(Data.SqliteTooOld.Found),
                required: SqliteVersion.FromNumber(Data.SqliteTooOld.Required)),
            FactsErrorCode.Internal => new EngineBugException(message),
            _ => new UnknownErrorCodeException(message, (uint) code),
        };
    }

    private readonly string FormatMessage()
    {
        var message = Message.ToString();
        if (DetailLength == 0)
        {
            return message;
        }
        ReadOnlySpan<byte> detail = Detail;
        return $"{message}: {Encoding.UTF8.GetString(detail[..checked((int) DetailLength)])}";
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
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeSqliteTooOld
{
    internal uint Found;
    internal uint Required;
}

/// <summary><c>FactsText</c> in facts.h.</summary>
[StructLayout(LayoutKind.Sequential)]
internal unsafe struct NativeText
{
    internal byte* Data;
    internal nuint Length;

    public override readonly string ToString() =>
        Encoding.UTF8.GetString(new ReadOnlySpan<byte>(Data, checked((int) Length)));
}
