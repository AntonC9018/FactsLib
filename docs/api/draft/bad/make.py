# Writes bad/Use.cs from cases.txt: one misuse per line, each must fail to compile.
cases = [line.split('|', 1) for line in open('../cases.txt').read().splitlines() if line]
body = '\n'.join(f'        {code} // {what}' for what, code in cases)
open('Use.cs', 'w').write(f'''using FactsLib;

static class Bad
{{
    static void M(FactsBuilder facts, FactKind<Page> pages, PropertyId<Page, int> dpi,
        PropertyId<string> required, OptionalPropertyId<int> count, OptionalPropertyId<string> name,
        OptionalPropertyId<string> scanner, FactKind kind, PropertyId<FileContent> image, Fact p1,
        Fact<Pdf> pdfFact, Accessor a, Accessor<Pdf> pdfAccessor, FactKeyBuilder key, ChangeSet changes,
        PartitionKey batches, PartitionKey<Year> years, FactsEngine engine, PartitionOptions options,
        Partition year, FileContent file, Accessor<FileContent> fileAccessor, CancellationToken ct)
    {{
{body}
    }}
}}
''')
