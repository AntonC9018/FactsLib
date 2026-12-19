using System.Reflection;
using FactsLib;

var fb = new FactsBuilder();
var rules = new ThesisRules(fb);
_ = new Ch6Rules(fb);
foreach (var r in fb.Rules) { Console.WriteLine($"{r.Name}: output {r.Output}"); foreach (var s in r.Steps) Console.WriteLine("   " + s); }

// ---- fake data and a fake run ----
var store = new FakeStore();
store.Record(new Pdf("ion.pdf", new FileContent("x")));
foreach (var (n, t, name) in new[] { (1, DocType.Title, "Ion"), (2, DocType.Other, null), (3, DocType.Useless, null), (4, DocType.Title, "Ana") })
{
    store.Record(new Page(new PageKey("ion.pdf", n), new FileContent("img")));
    store.Record(new Classification(new PageKey("ion.pdf", n), t, name));
}
store.Record(new Page(new PageKey("other.pdf", 1), new FileContent("img")));

// Attribute job built by evaluating the Where expression compiled from the lambda in the rule.
var attr = (Rule<AttributeInputs, PageOwner[]>)fb.Rules.Single(r => r.Name == "attribute");
var pdf = store.All<Pdf>().Single();
var plain = new AttributeInputs(pdf.Value, null!, null!);
var pages = attr.Builders.OfType<SetLookupBuilder<AttributeInputs, Page>>().Single();
var matched = store.All<Page>().Where(p => pages.WhereExpr!.Compile()(plain, p.Value)).ToList();
var clsAll = store.All<Classification>().Where(c => matched.Any(m => FactMeta<PageKey>.KeySlots.Length >= 0 && c.Page.Equals(m.Key))).ToList();
var inputs = new Inputs<AttributeInputs>([pdf, new FactCollection<Page>(matched), new FactCollection<Classification>(clsAll)]);
var job = new Job<AttributeInputs, PageOwner[]>(inputs);
await ThesisJobs.Attribute(new Chunk<AttributeInputs, PageOwner[]>([job]), default);
Console.WriteLine("attribute result: " + string.Join(", ", ((PageOwner[])job.Result!).Select(o => $"{o.Page.Number}->{o.Student}")));

var cj = new Job<ClassifyInputs, Classification>(new Inputs<ClassifyInputs>([store.All<Page>().First()]));
await ThesisJobs.Classify(new Chunk<ClassifyInputs, Classification>([cj]), default);
Console.WriteLine("classify result: " + cj.Result);

// ---- nullability probes ----
var ctx = new NullabilityInfoContext();
foreach (var pi in typeof(PackageInputs).GetProperties())
    Console.WriteLine($"PackageInputs.{pi.Name}: {ctx.Create(pi).ReadState}");
foreach (var pi in typeof(MixedOutputs).GetProperties())
    Console.WriteLine($"MixedOutputs.{pi.Name}: {ctx.Create(pi).ReadState}");
foreach (var pi in typeof(TagInputs).GetProperties())
    Console.WriteLine($"TagInputs.{pi.Name}: type={pi.PropertyType} {ctx.Create(pi).ReadState}");
Console.WriteLine("typeof(Rule<I,Package?>) == typeof(Rule<I,Package>): " + (typeof(Rule<TagInputs, Package?>) == typeof(Rule<TagInputs, Package>)));
Console.WriteLine("generic arg nullability of 'opt-class' vs 'one-class' rule objects: "
    + fb.Rules.Single(r => r.Name == "opt-class").Output + " / " + fb.Rules.Single(r => r.Name == "one-class").Output);
// Accessor<Year>.Value resolution
var h = new Holder(new Year(7)); store.Record(h);
Year viaInstance = store.All<Holder>().Single().Year.Value;   // instance member wins; generated extension 'Value' (int) is shadowed
Console.WriteLine("Accessor<Year>.Value resolved to the instance member: " + viaInstance);
Console.WriteLine("Oblivious.Sup: " + ctx.Create(typeof(Oblivious).GetProperty("Sup")!).ReadState);
record ThesisSettings(ChunkSizes ChunkSizes);
record ChunkSizes(int Split, int Classify, int Attribute);
static class Ch4 { public static async Task Go(ThesisRules rules, ThesisSettings settings, CancellationToken ct) {
using (var run = new FakeRun())
{
    await run.ExecuteAll(pass =>
    {
        pass.Run(rules.Classify, settings.ChunkSizes.Classify, ThesisJobs.Classify);
        pass.Run(rules.Attribute, settings.ChunkSizes.Attribute, ThesisJobs.Attribute);
    }, ct);
    run.Finish();
} } }
