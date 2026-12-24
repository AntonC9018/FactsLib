using System.Globalization;
using System.Runtime.CompilerServices;
using System.Text.RegularExpressions;
using FactsLib.Native;

namespace FactsLib.Tests;

public sealed partial class NativeErrorTests
{
    [Fact]
    public void EveryCodeHasItsOwnException()
    {
        foreach (var code in Enum.GetValues<FactsErrorCode>())
        {
            if (code == FactsErrorCode.Ok)
            {
                continue;
            }
            var exception = default(NativeError).ToException(code);
            Assert.IsNotType<UnknownErrorCodeException>(exception);
        }
    }

    [Fact]
    public void UnknownCodeIsReported()
    {
        const uint unknown = 0x00040001;
        var exception = default(NativeError).ToException((FactsErrorCode) unknown);
        var reported = Assert.IsType<UnknownErrorCodeException>(exception);
        Assert.Equal(expected: unknown, actual: reported.Code);
    }

    [Fact]
    public void CodesAreThoseOfTheHeader()
    {
        var path = Path.Combine(AppContext.BaseDirectory, "facts.h");
        var header = File.ReadAllText(path);
        var inHeader = new Dictionary<string, uint>();
        foreach (Match match in ErrorCode().Matches(header))
        {
            var name = match.Groups["name"].Value.Replace(oldValue: "_", newValue: "");
            var value = match.Groups["value"].Value;
            inHeader.Add(name, uint.Parse(value, NumberStyles.HexNumber, CultureInfo.InvariantCulture));
        }

        var inCSharp = new Dictionary<string, uint>();
        foreach (var code in Enum.GetValues<FactsErrorCode>())
        {
            var name = code.ToString().ToUpperInvariant();
            inCSharp.Add(name, (uint) code);
        }
        Assert.Equal(expected: inHeader, actual: inCSharp);
    }

    [Fact]
    public void SizeIsThatOfTheHeader()
    {
        var path = Path.Combine(AppContext.BaseDirectory, "facts.h");
        var header = File.ReadAllText(path);
        Assert.Contains(
            expectedSubstring: $"#define FACTS_DETAIL_SIZE {NativeError.DetailSize}\n",
            actualString: header,
            StringComparison.Ordinal);
        // The Rust code checks the same number.
        Assert.Equal(expected: 512, actual: Unsafe.SizeOf<NativeError>());
        Assert.Equal(
            expected: (3 * Unsafe.SizeOf<NativeText>()) + (2 * sizeof(uint)) + sizeof(ulong),
            actual: Unsafe.SizeOf<NativeOpenOptions>());
    }

    [Fact]
    public void DetailIsPartOfTheMessage()
    {
        var error = default(NativeError);
        "here, not this"u8.CopyTo(error.Detail);
        error.DetailLength = 4;
        var exception = error.ToException(FactsErrorCode.Internal);
        Assert.Equal(expected: ": here", actual: exception.Message);
    }

    [GeneratedRegex(@"FACTS_(ERROR_(?<name>\w+)|(?<name>OK)) = (0x)?(?<value>[0-9A-F]+),")]
    private static partial Regex ErrorCode();
}
