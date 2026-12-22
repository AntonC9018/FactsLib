using System.Globalization;
using System.Runtime.InteropServices;

namespace FactsLib;

/// <summary>A version of SQLite, such as 3.55.0.</summary>
// This is also `FactsSqliteVersion` of facts.h, which documents the bits.
[StructLayout(LayoutKind.Sequential)]
public readonly record struct SqliteVersion : IComparable<SqliteVersion>, ISpanFormattable
{
    private const int MajorShift = 20;
    private const int MinorShift = 10;
    private const uint MaxMajor = 0xFFF;
    private const uint PartMask = 0x3FF;

    private readonly uint _packed;

    /// <summary>Creates a version, for example to compare with the one in use.</summary>
    /// <exception cref="ArgumentOutOfRangeException">
    /// A part is negative, <paramref name="major" /> is over 4095, or another part is over 1023.
    /// </exception>
    public SqliteVersion(int major, int minor, int patch)
    {
        ArgumentOutOfRangeException.ThrowIfGreaterThan(value: (uint) major, other: MaxMajor, nameof(major));
        ArgumentOutOfRangeException.ThrowIfGreaterThan(value: (uint) minor, other: PartMask, nameof(minor));
        ArgumentOutOfRangeException.ThrowIfGreaterThan(value: (uint) patch, other: PartMask, nameof(patch));
        _packed = ((uint) major << MajorShift) | ((uint) minor << MinorShift) | (uint) patch;
    }

    /// <summary>The 3 in 3.55.1.</summary>
    public int Major => (int) (_packed >> MajorShift);

    /// <summary>The 55 in 3.55.1.</summary>
    public int Minor => (int) ((_packed >> MinorShift) & PartMask);

    /// <summary>The 1 in 3.55.1.</summary>
    public int Patch => (int) (_packed & PartMask);

    /// <summary>Whether the left version is older.</summary>
    public static bool operator <(SqliteVersion left, SqliteVersion right) =>
        left._packed < right._packed;

    /// <summary>Whether the left version is older or the same.</summary>
    public static bool operator <=(SqliteVersion left, SqliteVersion right) =>
        left._packed <= right._packed;

    /// <summary>Whether the left version is newer.</summary>
    public static bool operator >(SqliteVersion left, SqliteVersion right) =>
        left._packed > right._packed;

    /// <summary>Whether the left version is newer or the same.</summary>
    public static bool operator >=(SqliteVersion left, SqliteVersion right) =>
        left._packed >= right._packed;

    /// <inheritdoc />
    public int CompareTo(SqliteVersion other) => _packed.CompareTo(other._packed);

    /// <summary>Returns text such as 3.55.0.</summary>
    public override string ToString() =>
        string.Create(CultureInfo.InvariantCulture, $"{Major}.{Minor}.{Patch}");

    /// <summary>Returns text such as 3.55.0. There are no other formats.</summary>
    /// <exception cref="FormatException"><paramref name="format" /> is not empty.</exception>
    public string ToString(string? format, IFormatProvider? formatProvider)
    {
        RefuseFormat(format);
        return ToString();
    }

    /// <summary>Writes text such as 3.55.0. There are no other formats.</summary>
    /// <exception cref="FormatException"><paramref name="format" /> is not empty.</exception>
    public bool TryFormat(
        Span<char> destination,
        out int charsWritten,
        ReadOnlySpan<char> format,
        IFormatProvider? provider)
    {
        RefuseFormat(format);
        return destination.TryWrite(
            CultureInfo.InvariantCulture,
            $"{Major}.{Minor}.{Patch}",
            out charsWritten);
    }

    private static void RefuseFormat(ReadOnlySpan<char> format)
    {
        if (!format.IsEmpty)
        {
            throw new FormatException("A version of SQLite has only one format");
        }
    }
}
