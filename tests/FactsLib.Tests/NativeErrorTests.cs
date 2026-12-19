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
            inHeader.Add(name, uint.Parse(value, CultureInfo.InvariantCulture));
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
        Assert.Equal(expected: 512, actual: Unsafe.SizeOf<NativeError>());
    }

    [GeneratedRegex(@"FACTS_(ERROR_(?<name>\w+)|(?<name>OK)) = (?<value>\d+),")]
    private static partial Regex ErrorCode();
}
