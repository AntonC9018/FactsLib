using System.Collections.Immutable;
using System.Text;
using FactsLib.Shared;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp.Syntax;
using Microsoft.CodeAnalysis.Text;

namespace FactsLib.SourceGenerator;

[Generator(LanguageNames.CSharp)]
public sealed class FactsGenerator : IIncrementalGenerator
{
    public void Initialize(IncrementalGeneratorInitializationContext context)
    {
        IncrementalValuesProvider<FactKindModel?> factKinds = context.SyntaxProvider
            .ForAttributeWithMetadataName(
                MetadataNames.FactKindAttribute,
                predicate: static (node, _) => node is TypeDeclarationSyntax,
                transform: static (ctx, _) =>
                {
                    if (ctx.TargetSymbol is not INamedTypeSymbol type)
                    {
                        return null;
                    }

                    FactKindAnalysisResult result = FactTypeAnalyzer.AnalyzeFactKind(type);
                    return result.Model;
                })
            .Where(static m => m is not null);

        IncrementalValuesProvider<PartitionKeyModel?> partitionKeys = context.SyntaxProvider
            .CreateSyntaxProvider(
                predicate: static (node, _) => IsPartitionKeyInvocation(node),
                transform: static (ctx, _) =>
                {
                    var invocation = (InvocationExpressionSyntax) ctx.Node;
                    if (ctx.SemanticModel.GetSymbolInfo(invocation).Symbol is not IMethodSymbol method)
                    {
                        return null;
                    }

                    if (method.Name != "PartitionKey" || method.TypeArguments.Length != 1)
                    {
                        return null;
                    }

                    bool isFactsBuilder = method.ContainingType is not null
                        && TypeClassification.GetFullMetadataName(method.ContainingType) == MetadataNames.FactsBuilder;
                    if (!isFactsBuilder)
                    {
                        return null;
                    }

                    PartitionKeyModel? partitionKey = FactTypeAnalyzer.AnalyzePartitionKey(method.TypeArguments[0]);
                    return partitionKey;
                })
            .Where(static m => m is not null);

        var combined = factKinds.Collect().Combine(partitionKeys.Collect());

        context.RegisterSourceOutput(combined, static (spc, pair) =>
        {
            ImmutableArray<FactKindModel> kinds = pair.Left
                .Where(static k => k is not null)
                .Select(static k => k!)
                .GroupBy(static k => k.Object.MetadataKey, StringComparer.Ordinal)
                .Select(static g => g.First())
                .OrderBy(static k => k.Object.MetadataKey, StringComparer.Ordinal)
                .ToImmutableArray();

            ImmutableArray<PartitionKeyModel> keys = pair.Right
                .Where(static k => k is not null)
                .Select(static k => k!)
                .GroupBy(static k => k.MetadataKey, StringComparer.Ordinal)
                .Select(static g => g.First())
                .OrderBy(static k => k.MetadataKey, StringComparer.Ordinal)
                .ToImmutableArray();

            if (kinds.Length == 0 && keys.Length == 0)
            {
                return;
            }

            string source = Emit(kinds, keys);
            spc.AddSource("FactsLib.Generated.g.cs", SourceText.From(source, Encoding.UTF8));
        });
    }

    private static bool IsPartitionKeyInvocation(SyntaxNode node)
    {
        return node is InvocationExpressionSyntax
        {
            Expression: MemberAccessExpressionSyntax
            {
                Name: GenericNameSyntax
                {
                    Identifier.ValueText: "PartitionKey",
                    TypeArgumentList.Arguments.Count: 1,
                },
            } or MemberBindingExpressionSyntax
            {
                Name: GenericNameSyntax
                {
                    Identifier.ValueText: "PartitionKey",
                    TypeArgumentList.Arguments.Count: 1,
                },
            },
        };
    }

    private sealed class KeyShapeEntry
    {
        public KeyShapeEntry(string id, string keyTypeName, bool isInPlace, KeyMemberModel[] members)
        {
            Id = id;
            KeyTypeName = keyTypeName;
            IsInPlace = isInPlace;
            Members = members;
        }

        public string Id { get; }
        public string KeyTypeName { get; }
        public bool IsInPlace { get; }
        public KeyMemberModel[] Members { get; }
        public string ShapeClassName => $"__FactsKey_{Id}";
        public string InPlaceClassName => $"__FactsKeyInPlace_{Id}";
    }

    private static string Emit(
        ImmutableArray<FactKindModel> kinds,
        ImmutableArray<PartitionKeyModel> partitionKeys)
    {
        var sb = new StringBuilder();
        sb.AppendLine("// <auto-generated/>");
        sb.AppendLine("#nullable enable");
        sb.AppendLine("#pragma warning disable CS1591");
        sb.AppendLine();

        // Deduplicate nested types across all fact kinds.
        var nestedTypes = new Dictionary<string, ObjectModel>(StringComparer.Ordinal);
        foreach (FactKindModel kind in kinds)
        {
            foreach (ObjectModel nested in kind.NestedTypes.AsImmutableArray())
            {
                if (!nestedTypes.ContainsKey(nested.MetadataKey))
                {
                    nestedTypes[nested.MetadataKey] = nested;
                }
            }
        }

        List<ObjectModel> orderedNested = nestedTypes.Values
            .OrderBy(static n => n.MetadataKey, StringComparer.Ordinal)
            .ToList();

        // Deduplicate KeyShape definitions.
        var keyShapes = new Dictionary<string, KeyShapeEntry>(StringComparer.Ordinal);
        var kindKeyShapeMap = new Dictionary<string, KeyShapeEntry>(StringComparer.Ordinal);
        int keyIndex = 0;

        foreach (FactKindModel kind in kinds)
        {
            KeyMemberModel[] km = kind.Keys.AsImmutableArray().ToArray();
            if (km.Length == 1)
            {
                KeyMemberModel single = km[0];
                string cacheKey = $"S|{single.GlobalTypeName}";
                if (!keyShapes.TryGetValue(cacheKey, out KeyShapeEntry? entry))
                {
                    string id = $"{keyIndex++}_{TypeClassification.SanitizeIdentifier(single.GlobalTypeName)}";
                    entry = new KeyShapeEntry(
                        id: id,
                        keyTypeName: single.GlobalTypeName,
                        isInPlace: single.IsInPlace,
                        members: km);
                    keyShapes[cacheKey] = entry;
                }

                kindKeyShapeMap[kind.Object.MetadataKey] = entry;
            }
            else
            {
                string memberTypes = string.Join(", ", km.Select(static k => k.GlobalTypeName));
                string tupleType = $"({memberTypes})";
                string cacheKey = $"M|{tupleType}";
                if (!keyShapes.TryGetValue(cacheKey, out KeyShapeEntry? entry))
                {
                    string id = $"{keyIndex++}_{kind.Object.ShortName}";
                    entry = new KeyShapeEntry(
                        id: id,
                        keyTypeName: tupleType,
                        isInPlace: false,
                        members: km);
                    keyShapes[cacheKey] = entry;
                }

                kindKeyShapeMap[kind.Object.MetadataKey] = entry;
            }
        }

        // Emit FactShape<T> file classes.
        var factShapeNames = new Dictionary<string, string>(StringComparer.Ordinal);
        for (int i = 0; i < kinds.Length; i++)
        {
            FactKindModel kind = kinds[i];
            string shapeName = $"__FactsShape_{i}_{kind.Object.ShortName}";
            factShapeNames[kind.Object.MetadataKey] = shapeName;
            EmitFactShape(sb, shapeName, kind.Object);
        }

        // Emit NestedShape<T> file classes.
        var nestedShapeNames = new Dictionary<string, string>(StringComparer.Ordinal);
        for (int i = 0; i < orderedNested.Count; i++)
        {
            ObjectModel nested = orderedNested[i];
            string shapeName = $"__FactsNested_{i}_{nested.ShortName}";
            nestedShapeNames[nested.MetadataKey] = shapeName;
            EmitNestedShape(sb, shapeName, nested);
        }

        // Emit PartitionKeyShape<T> file classes.
        var partitionShapeNames = new Dictionary<string, string>(StringComparer.Ordinal);
        for (int i = 0; i < partitionKeys.Length; i++)
        {
            PartitionKeyModel pk = partitionKeys[i];
            string shapeName = $"__FactsPartitionKey_{i}_{pk.ShortName}";
            partitionShapeNames[pk.MetadataKey] = shapeName;
            EmitPartitionKeyShape(sb, shapeName, pk);
        }

        // Emit KeyShape<TKey> (and KeyShape<Accessor<TKey>> when in-place).
        foreach (KeyShapeEntry entry in keyShapes.Values)
        {
            EmitKeyShape(sb, entry);
        }

        // Emit ModuleInitializer registration class.
        sb.AppendLine("file static class __FactsInit");
        sb.AppendLine("{");
        sb.AppendLine("    [global::System.Runtime.CompilerServices.ModuleInitializer]");
        sb.AppendLine("    internal static void Run()");
        sb.AppendLine("    {");
        foreach (FactKindModel kind in kinds)
        {
            string shapeName = factShapeNames[kind.Object.MetadataKey];
            sb.AppendLine($"        global::FactsLib.Generated.FactShape<{kind.Object.GlobalTypeName}>.Register(new {shapeName}());");
        }

        foreach (ObjectModel nested in orderedNested)
        {
            string shapeName = nestedShapeNames[nested.MetadataKey];
            sb.AppendLine($"        global::FactsLib.Generated.NestedShape<{nested.GlobalTypeName}>.Register(new {shapeName}());");
        }

        foreach (PartitionKeyModel pk in partitionKeys)
        {
            string shapeName = partitionShapeNames[pk.MetadataKey];
            sb.AppendLine($"        global::FactsLib.Generated.PartitionKeyShape<{pk.GlobalTypeName}>.Register(new {shapeName}());");
        }

        sb.AppendLine("    }");
        sb.AppendLine("}");
        sb.AppendLine();

        // Group extension blocks by (Namespace, IsPublic, OwnerType) so static extension methods
        // for different fact types sharing the same key type never collide (CS0111).
        var groups = new Dictionary<(string Namespace, bool IsPublic, string OwnerKey), List<Action<StringBuilder, string>>>();
        void AddToGroup(string ns, bool isPublic, string ownerKey, Action<StringBuilder, string> writer)
        {
            var key = (ns, isPublic, ownerKey);
            if (!groups.TryGetValue(key, out List<Action<StringBuilder, string>>? list))
            {
                list = new List<Action<StringBuilder, string>>();
                groups[key] = list;
            }

            list.Add(writer);
        }

        var emittedAccessors = new HashSet<string>(StringComparer.Ordinal);

        foreach (FactKindModel kind in kinds)
        {
            KeyShapeEntry keyEntry = kindKeyShapeMap[kind.Object.MetadataKey];
            AddToGroup(
                ns: kind.Object.Namespace,
                isPublic: kind.Object.IsPublic,
                ownerKey: kind.Object.MetadataKey,
                (builder, indent) =>
                {
                    EmitFactKeyExtensions(builder, indent, kind, keyEntry);
                });
            if (emittedAccessors.Add(kind.Object.MetadataKey))
            {
                AddToGroup(
                    ns: kind.Object.Namespace,
                    isPublic: kind.Object.IsPublic,
                    ownerKey: kind.Object.MetadataKey,
                    (builder, indent) =>
                    {
                        EmitAccessorExtensions(builder, indent, kind.Object);
                    });
            }
        }

        foreach (ObjectModel nested in orderedNested)
        {
            if (emittedAccessors.Add(nested.MetadataKey))
            {
                AddToGroup(
                    ns: nested.Namespace,
                    isPublic: nested.IsPublic,
                    ownerKey: nested.MetadataKey,
                    (builder, indent) =>
                    {
                        EmitAccessorExtensions(builder, indent, nested);
                    });
            }
        }

        var orderedGroups = groups
            .OrderBy(static g => g.Key.Namespace, StringComparer.Ordinal)
            .ThenByDescending(static g => g.Key.IsPublic)
            .ThenBy(static g => g.Key.OwnerKey, StringComparer.Ordinal);
        foreach (var group in orderedGroups)
        {
            string ns = group.Key.Namespace;
            string accessibility = "internal";
            if (group.Key.IsPublic)
            {
                accessibility = "public";
            }

            string className = BuildExtensionClassName(group.Key.OwnerKey);
            string indent = "        ";
            if (string.IsNullOrEmpty(ns))
            {
                indent = "    ";
            }

            if (!string.IsNullOrEmpty(ns))
            {
                sb.AppendLine($"namespace {ns}");
                sb.AppendLine("{");
                sb.AppendLine($"    {accessibility} static class {className}");
                sb.AppendLine("    {");
            }
            else
            {
                sb.AppendLine($"{accessibility} static class {className}");
                sb.AppendLine("{");
            }

            for (int i = 0; i < group.Value.Count; i++)
            {
                if (i > 0)
                {
                    sb.AppendLine();
                }

                group.Value[i](sb, indent);
            }

            if (!string.IsNullOrEmpty(ns))
            {
                sb.AppendLine("    }");
                sb.AppendLine("}");
            }
            else
            {
                sb.AppendLine("}");
            }

            sb.AppendLine();
        }

        return sb.ToString();
    }

    private static void EmitFactShape(StringBuilder sb, string shapeName, ObjectModel obj)
    {
        sb.AppendLine($"file sealed class {shapeName} : global::FactsLib.Generated.FactShape<{obj.GlobalTypeName}>");
        sb.AppendLine("{");
        sb.AppendLine("    public override void Declare(global::FactsLib.Generated.ShapeBuilder p)");
        sb.AppendLine("    {");
        foreach (LeafPropertyModel leaf in obj.Leaves.AsImmutableArray())
        {
            if (leaf.IsOptional)
            {
                sb.AppendLine($"        p.AddOptional<{leaf.GlobalTypeName}>(\"{leaf.FlatName}\");");
            }
            else
            {
                string flag = "global::FactsLib.PropertyFlags.None";
                if (leaf.IsKey)
                {
                    flag = "global::FactsLib.PropertyFlags.Key";
                }

                sb.AppendLine($"        p.Add<{leaf.GlobalTypeName}>(\"{leaf.FlatName}\", {flag});");
            }
        }

        sb.AppendLine("    }");
        sb.AppendLine();
        sb.AppendLine($"    public override void Write({obj.GlobalTypeName} v, global::FactsLib.Generated.ShapeWriter t)");
        sb.AppendLine("    {");
        ImmutableArray<LeafPropertyModel> leaves = obj.Leaves.AsImmutableArray();
        for (int i = 0; i < leaves.Length; i++)
        {
            string expr = BuildAccessExpression("v", leaves[i].AccessPath.AsImmutableArray());
            sb.AppendLine($"        t.Set({i}, {expr});");
        }

        sb.AppendLine("    }");
        sb.AppendLine();
        sb.AppendLine($"    public override {obj.GlobalTypeName} Read(global::FactsLib.Accessor<{obj.GlobalTypeName}> s)");
        sb.AppendLine("    {");
        EmitObjectConstruction(sb, obj, "        ");
        sb.AppendLine("    }");
        sb.AppendLine("}");
        sb.AppendLine();
    }

    private static void EmitNestedShape(StringBuilder sb, string shapeName, ObjectModel obj)
    {
        sb.AppendLine($"file sealed class {shapeName} : global::FactsLib.Generated.NestedShape<{obj.GlobalTypeName}>");
        sb.AppendLine("{");
        sb.AppendLine($"    public override {obj.GlobalTypeName} Read(global::FactsLib.Accessor<{obj.GlobalTypeName}> s)");
        sb.AppendLine("    {");
        EmitObjectConstruction(sb, obj, "        ");
        sb.AppendLine("    }");
        sb.AppendLine("}");
        sb.AppendLine();
    }

    private static void EmitObjectConstruction(StringBuilder sb, ObjectModel obj, string indent)
    {
        var memberTypes = obj.Members
            .AsImmutableArray()
            .ToDictionary(
                keySelector: static m => m.Name,
                elementSelector: static m => m.GlobalTypeName,
                comparer: StringComparer.Ordinal);

        string ReadExpr(CtorArgModel arg)
        {
            string valueType = memberTypes[arg.MemberName];
            if (!arg.IsInPlace)
            {
                if (arg.IsOptional)
                {
                    return $"global::FactsLib.Generated.Parts.GetOptionalValueAt<{obj.GlobalTypeName}, {valueType}>(s, {arg.LeafStartIndex})";
                }

                return $"global::FactsLib.Generated.Parts.GetValueAt<{obj.GlobalTypeName}, {valueType}>(s, {arg.LeafStartIndex})";
            }

            if (arg.IsOptional)
            {
                return $"global::FactsLib.Generated.Parts.GetOptionalAccessorAt<{obj.GlobalTypeName}, {valueType}>(s, {arg.LeafStartIndex})?.GetValue()";
            }

            return $"global::FactsLib.Generated.Parts.GetAccessorAt<{obj.GlobalTypeName}, {valueType}>(s, {arg.LeafStartIndex}).GetValue()";
        }

        if (obj.UseObjectInitializer)
        {
            sb.AppendLine($"{indent}return new {obj.GlobalTypeName}");
            sb.AppendLine($"{indent}{{");
            foreach (CtorArgModel m in obj.InitMembers.AsImmutableArray())
            {
                string escaped = TypeClassification.EscapeIdentifier(m.MemberName);
                sb.AppendLine($"{indent}    {escaped} = {ReadExpr(m)},");
            }

            sb.AppendLine($"{indent}}};");
            return;
        }

        string args = string.Join(", ", obj.CtorArgs.AsImmutableArray().Select(ReadExpr));
        ImmutableArray<CtorArgModel> inits = obj.InitMembers.AsImmutableArray();
        if (inits.Length == 0)
        {
            sb.AppendLine($"{indent}return new {obj.GlobalTypeName}({args});");
        }
        else
        {
            sb.AppendLine($"{indent}return new {obj.GlobalTypeName}({args})");
            sb.AppendLine($"{indent}{{");
            foreach (CtorArgModel m in inits)
            {
                string escaped = TypeClassification.EscapeIdentifier(m.MemberName);
                sb.AppendLine($"{indent}    {escaped} = {ReadExpr(m)},");
            }

            sb.AppendLine($"{indent}}};");
        }
    }

    private static void EmitPartitionKeyShape(StringBuilder sb, string shapeName, PartitionKeyModel pk)
    {
        sb.AppendLine($"file sealed class {shapeName} : global::FactsLib.Generated.PartitionKeyShape<{pk.GlobalTypeName}>");
        sb.AppendLine("{");
        sb.AppendLine("    public override void Declare(global::FactsLib.Generated.ShapeBuilder p)");
        sb.AppendLine("    {");
        foreach (LeafPropertyModel leaf in pk.Leaves.AsImmutableArray())
        {
            sb.AppendLine($"        p.Add<{leaf.GlobalTypeName}>(\"{leaf.FlatName}\", global::FactsLib.PropertyFlags.Key);");
        }

        sb.AppendLine("    }");
        sb.AppendLine();
        sb.AppendLine($"    public override void Write({pk.GlobalTypeName} v, global::FactsLib.Generated.ShapeWriter t)");
        sb.AppendLine("    {");
        ImmutableArray<LeafPropertyModel> leaves = pk.Leaves.AsImmutableArray();
        for (int i = 0; i < leaves.Length; i++)
        {
            string expr = BuildAccessExpression("v", leaves[i].AccessPath.AsImmutableArray());
            sb.AppendLine($"        t.Set({i}, {expr});");
        }

        sb.AppendLine("    }");
        sb.AppendLine("}");
        sb.AppendLine();
    }

    private static void EmitKeyShape(StringBuilder sb, KeyShapeEntry entry)
    {
        sb.AppendLine($"file sealed class {entry.ShapeClassName} : global::FactsLib.Generated.KeyShape<{entry.KeyTypeName}>");
        sb.AppendLine("{");
        sb.AppendLine($"    public static readonly {entry.ShapeClassName} Shape = new();");
        sb.AppendLine($"    public override void Write({entry.KeyTypeName} k, global::FactsLib.Generated.ShapeWriter t)");
        sb.AppendLine("    {");
        if (entry.Members.Length == 1)
        {
            KeyMemberModel single = entry.Members[0];
            ImmutableArray<LeafPropertyModel> leaves = single.Leaves.AsImmutableArray();
            for (int i = 0; i < leaves.Length; i++)
            {
                ImmutableArray<AccessStepModel> path = ImmutableArray<AccessStepModel>.Empty;
                if (single.IsNested)
                {
                    path = leaves[i].AccessPath.AsImmutableArray();
                }

                string expr = BuildAccessExpression("k", path);
                sb.AppendLine($"        t.Set({i}, {expr});");
            }
        }
        else
        {
            int pos = 0;
            for (int m = 0; m < entry.Members.Length; m++)
            {
                KeyMemberModel member = entry.Members[m];
                ImmutableArray<LeafPropertyModel> leaves = member.Leaves.AsImmutableArray();
                string itemExpr = $"k.Item{m + 1}";
                for (int i = 0; i < leaves.Length; i++)
                {
                    ImmutableArray<AccessStepModel> innerPath = ImmutableArray<AccessStepModel>.Empty;
                    if (member.IsNested)
                    {
                        innerPath = leaves[i].AccessPath.AsImmutableArray();
                    }

                    string expr = BuildAccessExpression(itemExpr, innerPath);
                    sb.AppendLine($"        t.Set({pos}, {expr});");
                    pos++;
                }
            }
        }

        sb.AppendLine("    }");
        sb.AppendLine("}");
        sb.AppendLine();

        if (entry.IsInPlace)
        {
            string accessorType = $"global::FactsLib.Accessor<{entry.KeyTypeName}>";
            sb.AppendLine($"file sealed class {entry.InPlaceClassName} : global::FactsLib.Generated.KeyShape<{accessorType}>");
            sb.AppendLine("{");
            sb.AppendLine($"    public static readonly {entry.InPlaceClassName} Shape = new();");
            sb.AppendLine($"    public override void Write({accessorType} k, global::FactsLib.Generated.ShapeWriter t)");
            sb.AppendLine("    {");
            KeyMemberModel single = entry.Members[0];
            ImmutableArray<LeafPropertyModel> leaves = single.Leaves.AsImmutableArray();
            for (int i = 0; i < leaves.Length; i++)
            {
                LeafPropertyModel leaf = leaves[i];
                if (single.IsNested)
                {
                    if (leaf.IsInPlace)
                    {
                        string read = $"global::FactsLib.Generated.Parts.GetAccessorAt<{entry.KeyTypeName}, {leaf.GlobalTypeName}>(k, {i})";
                        sb.AppendLine($"        t.SetAccessor<{leaf.GlobalTypeName}>({i}, {read});");
                    }
                    else
                    {
                        string read = $"global::FactsLib.Generated.Parts.GetValueAt<{entry.KeyTypeName}, {leaf.GlobalTypeName}>(k, {i})";
                        sb.AppendLine($"        t.Set({i}, {read});");
                    }
                }
                else
                {
                    if (leaf.IsInPlace)
                    {
                        sb.AppendLine($"        t.SetAccessor<{leaf.GlobalTypeName}>({i}, k);");
                    }
                    else
                    {
                        sb.AppendLine($"        t.Set({i}, k);");
                    }
                }
            }

            sb.AppendLine("    }");
            sb.AppendLine("}");
            sb.AppendLine();
        }
    }

    private static void EmitFactKeyExtensions(
        StringBuilder sb,
        string indent,
        FactKindModel kind,
        KeyShapeEntry keyEntry)
    {
        string factType = kind.Object.GlobalTypeName;
        KeyMemberModel[] km = kind.Keys.AsImmutableArray().ToArray();

        sb.AppendLine($"{indent}extension({factType})");
        sb.AppendLine($"{indent}{{");
        if (km.Length == 1)
        {
            KeyMemberModel single = km[0];
            sb.AppendLine($"{indent}    public static global::FactsLib.FactKey<{factType}, {keyEntry.KeyTypeName}> NewKey({single.GlobalTypeName} {single.ParamName})");
            sb.AppendLine($"{indent}        => global::FactsLib.Generated.Parts.NewKey<{factType}, {keyEntry.KeyTypeName}>({single.ParamName}, {keyEntry.ShapeClassName}.Shape);");
            if (keyEntry.IsInPlace)
            {
                string accessorKeyType = $"global::FactsLib.Accessor<{keyEntry.KeyTypeName}>";
                sb.AppendLine($"{indent}    public static global::FactsLib.FactKey<{factType}, {accessorKeyType}> NewKey({accessorKeyType} {single.ParamName})");
                sb.AppendLine($"{indent}        => global::FactsLib.Generated.Parts.NewKey<{factType}, {accessorKeyType}>({single.ParamName}, {keyEntry.InPlaceClassName}.Shape);");
            }
        }
        else
        {
            string paramsDecl = string.Join(", ", km.Select(static k => $"{k.GlobalTypeName} {k.ParamName}"));
            string tupleItems = string.Join(", ", km.Select(static k => k.ParamName));
            string tupleArg = $"({tupleItems})";
            sb.AppendLine($"{indent}    public static global::FactsLib.FactKey<{factType}, {keyEntry.KeyTypeName}> NewKey({paramsDecl})");
            sb.AppendLine($"{indent}        => global::FactsLib.Generated.Parts.NewKey<{factType}, {keyEntry.KeyTypeName}>({tupleArg}, {keyEntry.ShapeClassName}.Shape);");
        }

        sb.AppendLine($"{indent}}}");
    }

    private static void EmitAccessorExtensions(StringBuilder sb, string indent, ObjectModel obj)
    {
        sb.AppendLine($"{indent}extension(global::FactsLib.Accessor<{obj.GlobalTypeName}> a)");
        sb.AppendLine($"{indent}{{");
        foreach (MemberModel member in obj.Members.AsImmutableArray())
        {
            string propName = TypeClassification.EscapeIdentifier(member.Name);
            if (member.IsInPlace)
            {
                if (member.IsOptional)
                {
                    sb.AppendLine($"{indent}    public global::FactsLib.Accessor<{member.GlobalTypeName}>? {propName} => global::FactsLib.Generated.Parts.GetOptionalAccessorAt<{obj.GlobalTypeName}, {member.GlobalTypeName}>(a, {member.LeafStartIndex});");
                }
                else
                {
                    sb.AppendLine($"{indent}    public global::FactsLib.Accessor<{member.GlobalTypeName}> {propName} => global::FactsLib.Generated.Parts.GetAccessorAt<{obj.GlobalTypeName}, {member.GlobalTypeName}>(a, {member.LeafStartIndex});");
                }
            }
            else
            {
                if (member.IsOptional)
                {
                    sb.AppendLine($"{indent}    public {member.GlobalTypeName}? {propName} => global::FactsLib.Generated.Parts.GetOptionalValueAt<{obj.GlobalTypeName}, {member.GlobalTypeName}>(a, {member.LeafStartIndex});");
                }
                else
                {
                    sb.AppendLine($"{indent}    public {member.GlobalTypeName} {propName} => global::FactsLib.Generated.Parts.GetValueAt<{obj.GlobalTypeName}, {member.GlobalTypeName}>(a, {member.LeafStartIndex});");
                }
            }
        }

        sb.AppendLine($"{indent}}}");
    }

    private static string BuildExtensionClassName(string ownerKey)
    {
        const string globalPrefix = "global::";
        const int maxSanitizedLength = 80;

        string stripped = ownerKey;
        if (stripped.StartsWith(globalPrefix, StringComparison.Ordinal))
        {
            stripped = stripped.Substring(globalPrefix.Length);
        }

        string sanitized = TypeClassification.SanitizeIdentifier(stripped);
        if (sanitized.Length > maxSanitizedLength)
        {
            sanitized = sanitized.Substring(startIndex: 0, length: maxSanitizedLength);
        }

        string hash = ComputeFnv1a64Hex(ownerKey);
        return $"FactsLibGeneratedExtensions_{sanitized}_{hash}";
    }

    private static string ComputeFnv1a64Hex(string value)
    {
        const ulong offsetBasis = 14695981039346656037UL;
        const ulong prime = 1099511628211UL;

        ulong hash = offsetBasis;
        foreach (char c in value)
        {
            hash ^= c;
            hash *= prime;
        }

        return hash.ToString("x16", System.Globalization.CultureInfo.InvariantCulture);
    }

    private static string BuildAccessExpression(string root, ImmutableArray<AccessStepModel> path)
    {
        if (path.Length == 0)
        {
            return root;
        }

        var sb = new StringBuilder(root);
        bool previousOptional = false;
        foreach (AccessStepModel step in path)
        {
            string separator = ".";
            if (previousOptional)
            {
                separator = "?.";
            }

            sb.Append(separator);
            sb.Append(TypeClassification.EscapeIdentifier(step.MemberName));
            previousOptional = step.IsOptional;
        }

        return sb.ToString();
    }
}
