using System.Globalization;
using System.Runtime.InteropServices;

namespace FactsLib;

/// <summary>
/// An error code of the operating system, such as "permission denied": <c>errno</c> on Linux, a Win32 error code on
/// Windows.
/// </summary>
public readonly record struct OsErrorCode
{
    /// <summary>Wraps a code. The systems use 0 for success, so it is not an error code.</summary>
    /// <exception cref="ArgumentOutOfRangeException"><paramref name="value" /> is 0.</exception>
    public OsErrorCode(int value)
    {
        ArgumentOutOfRangeException.ThrowIfZero(value);
        Value = value;
    }

    /// <summary>The number of the code.</summary>
    public int Value { get; }

    /// <summary>Returns the number of the code.</summary>
    public override string ToString() => Value.ToString(CultureInfo.InvariantCulture);
}

/// <summary>An <see cref="OsErrorCode" />, or nothing if the operating system reported no code.</summary>
// The native structs have it as a field.
[StructLayout(LayoutKind.Sequential)]
public readonly record struct OptionalOsErrorCode
{
    /// <summary>0 if there is no code.</summary>
    private readonly int _value;

    private OptionalOsErrorCode(int value)
    {
        _value = value;
    }

    /// <summary>No code.</summary>
    public static OptionalOsErrorCode Null => default;

    /// <summary>Whether the operating system reported a code.</summary>
    public bool HasValue => _value != 0;

    /// <summary>The code.</summary>
    /// <exception cref="InvalidOperationException">There is none.</exception>
    public OsErrorCode ValueOrThrow
    {
        get
        {
            if (!HasValue)
            {
                throw new InvalidOperationException("The operating system reported no error code.");
            }
            return new OsErrorCode(_value);
        }
    }

    /// <summary>Returns the code if there is one.</summary>
    public bool TryGetValue(out OsErrorCode code)
    {
        if (!HasValue)
        {
            code = default;
            return false;
        }
        code = new OsErrorCode(_value);
        return true;
    }

    /// <summary>Returns the number of the code, or an empty text if there is none.</summary>
    public override string ToString()
    {
        if (!HasValue)
        {
            return string.Empty;
        }
        return ValueOrThrow.ToString();
    }

    /// <summary>Wraps a code.</summary>
    public static implicit operator OptionalOsErrorCode(OsErrorCode code) => new(code.Value);

    /// <summary>Returns the code.</summary>
    /// <exception cref="InvalidOperationException">There is none.</exception>
    public static explicit operator OsErrorCode(OptionalOsErrorCode code) => code.ValueOrThrow;
}
