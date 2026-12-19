using FactsLib;
// ---- chapter 6 (verbatim) ----
[Fact] record Student([FactKey] int Id, string Name, string? Supervisor);
[Fact] record Supervisor([FactKey] string Name, string Email);
[Fact] record Submission([FactKey] int Id, int Student, DateTime SubmittedAt, FileContent Thesis);
[Fact] record Package([FactKey] int Student, FileContent Zip);

record PackageInputs(Student Student, Submission Submission, Supervisor? Supervisor);

// ---- chapter 3 multi-output (PdfInfo is not defined in the guide; added) ----
[Fact] record PdfInfo([FactKey] string Path, int Pages);
record SplitOutputs(PdfInfo Info, Page[] Pages);
record MixedOutputs(Classification? Maybe, PageOwner[] Many, Package One);

// ---- struct fact, optional struct lookup ----
[Fact] record struct Tag([FactKey] int Id, string Label);
record TagInputs(Student Student, Tag? Tag, Tag Required);
record Setting([FactKey] Year Year);   // Year(int Value) used through an accessor
[Fact] record Holder([FactKey] Year Year);

class Ch6Rules
{
    public Ch6Rules(FactsBuilder facts)
    {
        var Package = facts.Rule<PackageInputs, Package>("package", version: 1);
        Package.Anchor(i => i.Student);
        Package.Lookup(i => i.Submission)                       // draft name
            .Where((i, s) => s.Student == i.Student.Id)
            .PickGreatest(s => s.SubmittedAt);                  // draft name
        Package.Lookup(i => i.Supervisor)
            .Where((i, s) => s.Name == i.Student.Supervisor);

        var t = facts.Rule<TagInputs, Tag?>("tag", 1);
        t.Lookup(i => i.Tag).Where((i, g) => g.Id == i.Student.Id);
        t.Lookup(i => i.Required).Where((i, g) => g.Id == i.Student.Id);
        facts.Rule<TagInputs, Package?>("opt-class", 1);
        facts.Rule<TagInputs, Package>("one-class", 1);
        facts.Rule<TagInputs, SplitOutputs>("split2", 1);
        facts.Rule<TagInputs, MixedOutputs>("mixed", 1);
    }
}
#nullable disable
record Oblivious(Supervisor Sup);
#nullable restore
