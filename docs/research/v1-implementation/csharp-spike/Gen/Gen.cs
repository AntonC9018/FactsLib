using System.Collections.Immutable;
using System.Text;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp.Syntax;
using Microsoft.CodeAnalysis.Text;

[Generator]
public sealed class FactsGenerator : IIncrementalGenerator
{
    static readonly SymbolDisplayFormat Full = SymbolDisplayFormat.FullyQualifiedFormat
        .AddMiscellaneousOptions(SymbolDisplayMiscellaneousOptions.IncludeNullableReferenceTypeModifier);

    public void Initialize(IncrementalGeneratorInitializationContext ctx)
    {
        var facts = ctx.SyntaxProvider.ForAttributeWithMetadataName("FactsLib.FactAttribute",
            (n, _) => n is TypeDeclarationSyntax, (c, _) => (INamedTypeSymbol)c.TargetSymbol).Collect();
        var inputs = ctx.SyntaxProvider.CreateSyntaxProvider(
            (n, _) => n is InvocationExpressionSyntax { Expression: MemberAccessExpressionSyntax { Name: GenericNameSyntax { Identifier.Text: "Rule" } } },
            (c, ct) => c.SemanticModel.GetSymbolInfo(c.Node, ct).Symbol is IMethodSymbol { Name: "Rule", ContainingType.Name: "FactsBuilder" } m
                ? m.TypeArguments[0] as INamedTypeSymbol : null)
            .Where(s => s != null).Collect();
        ctx.RegisterSourceOutput(facts.Combine(inputs), (spc, x) => Emit(spc, x.Left, x.Right!));
    }

    static bool IsLeaf(ITypeSymbol t, IAssemblySymbol asm)
    {
        t = Under(t);
        return t.SpecialType != SpecialType.None || t.TypeKind == TypeKind.Enum || t.TypeKind == TypeKind.Array
            || !SymbolEqualityComparer.Default.Equals(t.ContainingAssembly, asm) || t.TypeKind != TypeKind.Struct;
    }
    static ITypeSymbol Under(ITypeSymbol t) =>
        t is INamedTypeSymbol { OriginalDefinition.SpecialType: SpecialType.System_Nullable_T } n ? n.TypeArguments[0] : t;
    static bool IsOptional(ITypeSymbol t) =>
        t.NullableAnnotation == NullableAnnotation.Annotated || t.OriginalDefinition.SpecialType == SpecialType.System_Nullable_T;
    static IEnumerable<IPropertySymbol> Props(INamedTypeSymbol t) =>
        t.GetMembers().OfType<IPropertySymbol>().Where(p => !p.IsStatic && !p.IsImplicitlyDeclared && p.DeclaredAccessibility == Accessibility.Public && p.Name != "EqualityContract");

    static int Size(ITypeSymbol t, IAssemblySymbol asm) =>
        IsLeaf(t, asm) ? 1 : Props((INamedTypeSymbol)Under(t)).Sum(p => Size(p.Type, asm));

    static void Emit(SourceProductionContext spc, ImmutableArray<INamedTypeSymbol> facts, ImmutableArray<INamedTypeSymbol?> ruleInputs)
    {
        var asm = facts.IsEmpty ? null : facts[0].ContainingAssembly;
        if (asm == null) return;
        // fact types and the nested struct types they use
        var shapes = new Dictionary<string, INamedTypeSymbol>();
        void Add(INamedTypeSymbol t)
        {
            var k = t.ToDisplayString();
            if (shapes.ContainsKey(k)) return;
            shapes[k] = t;
            foreach (var p in Props(t)) if (!IsLeaf(p.Type, asm)) Add((INamedTypeSymbol)Under(p.Type));
        }
        foreach (var f in facts) Add(f);

        var sb = new StringBuilder("using FactsLib;\nusing System.Runtime.CompilerServices;\n#nullable enable\n");
        sb.Append("internal static class GeneratedMeta {\n[ModuleInitializer] public static void Init() {\n");
        foreach (var t in shapes.Values)
        {
            var name = t.ToDisplayString(Full);
            var keys = new List<int>(); int slot = 0;
            foreach (var p in Props(t))
            {
                int sz = Size(p.Type, asm);
                if (p.GetAttributes().Any(a => a.AttributeClass?.Name == "FactKeyAttribute")
                    || (t.InstanceConstructors.SelectMany(c => c.Parameters).Any(pp => pp.Name == p.Name && pp.GetAttributes().Any(a => a.AttributeClass?.Name == "FactKeyAttribute"))))
                    keys.AddRange(Enumerable.Range(slot, sz));
                slot += sz;
            }
            sb.Append($"FactMeta<{name}>.Register({slot}, new int[]{{{string.Join(",", keys)}}}, (r, o) => new {name}(");
            slot = 0; var reads = new List<string>(); var writes = new StringBuilder();
            foreach (var p in Props(t))
            {
                var pt = p.Type.ToDisplayString(Full);
                if (IsLeaf(p.Type, asm)) { reads.Add($"({pt})r[o+{slot}]!"); writes.Append($"r[o+{slot}] = v.{p.Name};"); }
                else { reads.Add($"FactMeta<{pt}>.Read(r, o+{slot})"); writes.Append($"FactMeta<{pt}>.Write(v.{p.Name}, r, o+{slot});"); }
                slot += Size(p.Type, asm);
            }
            sb.Append(string.Join(", ", reads)).Append($"), (v, r, o) => {{ {writes} }});\n");
        }
        sb.Append("}}\n");

        sb.Append("internal static class GeneratedAccessors {\n");
        foreach (var t in shapes.Values)
        {
            sb.Append($"extension(Accessor<{t.ToDisplayString(Full)}> a) {{\n");
            int slot = 0;
            foreach (var p in Props(t))
            {
                string ret, body; var u = Under(p.Type); bool opt = IsOptional(p.Type);
                if (!IsLeaf(p.Type, asm)) { ret = $"Accessor<{u.ToDisplayString(Full)}>"; body = $"a.Nested<{u.ToDisplayString(Full)}>({slot})"; }
                else if (u.SpecialType == SpecialType.System_String || u.Name == "FileContent")
                { ret = $"Accessor<{u.ToDisplayString(Full)}>"; body = $"a.Nested<{u.ToDisplayString(Full)}>({slot})"; }
                else { ret = p.Type.ToDisplayString(Full); body = $"a.Leaf<{ret}>({slot})"; }
                if (ret.StartsWith("Accessor") && opt) { ret += "?"; body = $"a.Slots[{slot}] is null ? null : {body}"; }
                sb.Append($"  public {ret} {p.Name} => {body};\n");
                slot += Size(p.Type, asm);
            }
            sb.Append("}\n");
        }
        // inputs
        foreach (var t in ruleInputs.Where(x => x != null).Select(x => x!).Distinct(SymbolEqualityComparer.Default).Cast<INamedTypeSymbol>())
        {
            sb.Append($"extension(Inputs<{t.ToDisplayString(Full)}> i) {{\n"); int n = 0;
            foreach (var p in Props(t))
            {
                var pt = p.Type;
                string ret;
                if (pt is INamedTypeSymbol { Name: "FactCollection" } fc) ret = $"FactCollection<{fc.TypeArguments[0].ToDisplayString(Full)}>";
                else { ret = $"Accessor<{Under(pt).ToDisplayString(Full)}>" + (IsOptional(pt) ? "?" : ""); }
                sb.Append($"  public {ret} {p.Name} => i.Get<{ret}>({n++});\n");
            }
            sb.Append("}\n");
        }
        sb.Append("}\n");
        spc.AddSource("Facts.g.cs", SourceText.From(sb.ToString(), Encoding.UTF8));
    }
}
