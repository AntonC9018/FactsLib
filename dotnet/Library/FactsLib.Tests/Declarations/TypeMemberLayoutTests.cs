using System.Reflection;

namespace FactsLib.Tests;

public abstract class NonRecordWithCopyCtorBase
{
    protected internal int ProtectedInternalIgnored { get; set; }
}

public sealed class NonRecordWithCopyCtor : NonRecordWithCopyCtorBase
{
    public NonRecordWithCopyCtor(string id, int value)
    {
        Id = id;
        Value = value;
    }

    public NonRecordWithCopyCtor(NonRecordWithCopyCtor other)
    {
        Id = other.Id;
        Value = other.Value;
    }

    public string Id { get; }
    public int Value { get; }
}

public sealed class DuplicateCaseParamFact
{
    public DuplicateCaseParamFact(int count, int Count)
    {
        Count = count + Count;
    }

    public int Count { get; }
}

public sealed record NestedLayoutOuter(PageKey Key, string Label);

public sealed class TypeMemberLayoutTests
{
    [Fact]
    public void TypeMemberLayout_MatchesFactTypeAnalyzerParity()
    {
        var nonRecordMembers = TypeMemberLayout.Collect(typeof(NonRecordWithCopyCtor));
        Assert.False(nonRecordMembers.ContainsKey(nameof(NonRecordWithCopyCtor.ProtectedInternalIgnored)));
        ConstructorInfo? selectedCtor = TypeMemberLayout.SelectConstructor(
            typeof(NonRecordWithCopyCtor),
            nonRecordMembers,
            out ConstructorMemberBinding[] bindings);
        Assert.NotNull(selectedCtor);
        Assert.Equal(expected: 2, actual: bindings.Length);
        Assert.Equal(expected: 2, actual: CompositeLayout.GetLeafCount(typeof(NonRecordWithCopyCtor)));

        Assert.Equal(expected: 1, actual: CompositeLayout.GetLeafCount(typeof(DuplicateCaseParamFact)));
        Assert.Equal(expected: 3, actual: CompositeLayout.GetLeafCount(typeof(NestedLayoutOuter)));
    }
}
