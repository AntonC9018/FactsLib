namespace FactsLib.Native;

internal static class SqliteVersion
{
    /// <summary>Converts a number such as 3055000, which means 3.55.0.</summary>
    internal static Version FromNumber(uint number)
    {
        return new Version(
            major: (int) (number / 1_000_000),
            minor: (int) (number / 1_000 % 1_000),
            build: (int) (number % 1_000));
    }
}
