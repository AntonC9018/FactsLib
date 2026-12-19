using FactsLib;
using System.Linq.Expressions;
using Xunit;
#nullable disable
record Oblivious(Supervisor Sup);
#nullable enable
class NegTests
{
    void M(FactsBuilder facts)
    {
        var r = facts.Rule<AttributeInputs, PageOwner[]>("a", 1);
        r.LookupSet(i => i.Pages).Where((i, p) => p.Key.Pdf == i.Pdf?.Path);          // ?. in tree
        r.LookupSet(i => i.Pages).DependsOn(p => (p.Key, p.Image));                     // tuple in tree
        r.LookupSet(i => i.Pages).Where((i, p) => p.Key is { Number: 1 });             // pattern in tree
        r.LookupSet(i => i.Pages).Where((i, p) => p.Key.Number == Compute(i));         // method call, legal syntax
        r.LookupSet(i => i.Pages).Where((i, p) => { return true; });                    // statement lambda
        r.LookupSet(i => i.Pages).Where((i, p) => p.Key.Pdf.StartsWith("a"));          // legal in tree, engine rejects
    }
    static int Compute(AttributeInputs i) => 1;
}
[Fact] record Foo([FactKey] int Id);
