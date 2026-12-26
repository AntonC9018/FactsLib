using FactsLib.Generated;

namespace FactsLib.Tests;

/// <summary>Whether a job waits for a fact, which the type of the input says.</summary>
public sealed class InputNullabilityTests
{
    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    // The generator skips private types, so only the compiled code says what may be null.
    private sealed record Seen(Scan Pdf, ScanInfo Required, ScanInfo? Optional, ScanSize Size, ScanSize? OptionalSize);

    private sealed record Open<T>(T Fact, T? Maybe);

    private sealed record NotNull<T>(T Fact, T? Maybe) where T : notnull;

    private sealed record Class<T>(T Fact, T? Maybe) where T : class;

    [Fact]
    public void ATypeParameterMustSayThatItIsNotNull()
    {
        Assert.Equal(expected: [null, null], actual: Read<Open<ScanInfo>>());
        Assert.Equal(expected: [false, true], actual: Read<NotNull<ScanInfo>>());
        Assert.Equal(expected: [false, true], actual: Read<Class<ScanInfo>>());

        static bool?[] Read<TInputs>() where TInputs : notnull
        {
            return new[] { "Fact", "Maybe" }
                .Select(static name => typeof(TInputs).GetProperty(name))
                .Select(static property => InputsShape<TInputs>.MayBeNull(property!))
                .ToArray();
        }
    }

#nullable disable
    private sealed record Unknown(Scan Pdf, ScanInfo Info);

    public sealed record UnknownToGenerator(Scan Pdf, ScanInfo Info);
#nullable restore

    private static FactsBuilder NewBuilder()
    {
        var facts = new FactsBuilder();
        facts.PartitionKey<Year>();
        facts.Kind<Scan>();
        facts.Kind<ScanInfo>();
        facts.Kind<ScanSize>();
        facts.Kind<ScanPage>();
        return facts;
    }

    private static RuleBuilder<TInputs, ScanPage> NewRule<TInputs>(FactsBuilder facts) where TInputs : notnull
    {
        return facts.Rule<TInputs>()
            .Producing<ScanPage>()
            .Create("rule", version: 1);
    }

    [Fact]
    public async Task TheCompiledCodeSaysWhatMayBeNull()
    {
        using var temp = new TempFolder();
        var facts = NewBuilder();
        var rule = NewRule<Seen>(facts);
        rule.Anchor(i => i.Pdf);
        rule.Lookup(i => i.Required);
        rule.Lookup(i => i.Optional);
        rule.Lookup(i => i.Size);
        rule.Lookup(i => i.OptionalSize);
        var path = temp.PathOf("facts.db");
        await using var engine = await facts.Open($"Data Source={path}", Ct);

        Rule<Seen, ScanPage> declared = rule;
        var required = declared.Schema.Inputs.Select(static input => (input.Search as LookupSchema)?.IsRequired);
        Assert.Equal(expected: [null, true, false, true, false], actual: required);
    }

    [Fact]
    public async Task IfItIsUnknownTheRuleMustSay()
    {
        using var temp = new TempFolder();
        foreach (var blocks in new[] { false, true })
        {
            await Check<Unknown>(blocks, static rule => rule.Anchor(i => i.Pdf), static rule => rule.Lookup(i => i.Info));
            await Check<UnknownToGenerator>(
                blocks,
                static rule => rule.Anchor(i => i.Pdf),
                static rule => rule.Lookup(i => i.Info));
        }

        async Task Check<TInputs>(
            bool blocks,
            Action<RuleBuilder<TInputs, ScanPage>> anchor,
            Func<RuleBuilder<TInputs, ScanPage>, LookupBuilder<TInputs, ScanInfo>> declare) where TInputs : notnull
        {
            var facts = NewBuilder();
            var rule = NewRule<TInputs>(facts);
            anchor(rule);
            var lookup = declare(rule);
            var path = temp.PathOf($"{typeof(TInputs).Name}.db");
            if (blocks)
            {
                lookup.BlockedIfMissing();
                await using var engine = await facts.Open($"Data Source={path}", Ct);
                return;
            }
            var error = await Assert.ThrowsAsync<InvalidOperationException>(() => facts.Open($"Data Source={path}", Ct));
            Assert.Equal(
                expected: "Rule 'rule', input 'Info': its type does not say whether it may be null. "
                    + "Call BlockedIfMissing(), or enable nullable reference types for the class of the inputs. "
                    + "A type parameter also needs the constraint `notnull` or `class`.",
                actual: error.Message);
        }
    }
}
