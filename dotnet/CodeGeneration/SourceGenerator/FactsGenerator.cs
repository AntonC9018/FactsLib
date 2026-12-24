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

                    FactKindAnalysisResult result = FactTypeReader.AnalyzeFactKind(
                        type,
                        ctx.SemanticModel.Compilation);
                    return result.Model;
                })
            .Where(static m => m is not null);

        IncrementalValuesProvider<PartitionKeyModel?> partitionKeys = ReadTypeArguments(
            context,
            methodName: "PartitionKey",
            containingType: MetadataNames.FactsBuilder,
            FactTypeReader.AnalyzePartitionKey);
        IncrementalValuesProvider<InputsModel?> inputs = ReadTypeArguments(
            context,
            methodName: "Rule",
            containingType: MetadataNames.FactsBuilder,
            FactTypeReader.AnalyzeInputs);
        IncrementalValuesProvider<OutputsModel?> outputs = ReadTypeArguments(
            context,
            methodName: "Producing",
            containingType: MetadataNames.RuleOutputsBuilderGeneric,
            FactTypeReader.AnalyzeOutputs);

        var combined = factKinds.Collect()
            .Combine(partitionKeys.Collect())
            .Combine(inputs.Collect())
            .Combine(outputs.Collect());

        context.RegisterSourceOutput(combined, static (spc, all) =>
        {
            var (((kinds, partitionKeys), inputs), outputs) = all;
            var distinctKinds = DistinctByType(kinds, static k => k.Object.GlobalTypeName);
            var distinctPartitionKeys = DistinctByType(partitionKeys, static k => k.GlobalTypeName);
            var distinctInputs = DistinctByType(inputs, static i => i.GlobalTypeName);
            var distinctOutputs = DistinctByType(outputs, static o => o.GlobalTypeName);
            var model = new GeneratedModel(
                Kinds: distinctKinds,
                PartitionKeys: distinctPartitionKeys,
                Inputs: distinctInputs,
                Outputs: distinctOutputs);
            if (model.IsEmpty)
            {
                return;
            }

            string source = Emit(model);
            spc.AddSource("FactsLib.Generated.g.cs", SourceText.From(source, Encoding.UTF8));
        });
    }

    /// <summary>Reads the type argument of each call such as <c>facts.PartitionKey&lt;Year&gt;()</c>.</summary>
    private static IncrementalValuesProvider<TModel?> ReadTypeArguments<TModel>(
        IncrementalGeneratorInitializationContext context,
        string methodName,
        string containingType,
        Func<ITypeSymbol, Compilation, TModel?> analyze)
        where TModel : class
    {
        return context.SyntaxProvider
            .CreateSyntaxProvider(
                predicate: (node, _) => IsGenericInvocation(node, methodName),
                transform: (ctx, _) =>
                {
                    if (ctx.SemanticModel.GetSymbolInfo(ctx.Node).Symbol is not IMethodSymbol
                        {
                            TypeArguments: [var argument],
                            ContainingType: { } declaringType,
                        })
                    {
                        return null;
                    }

                    if (TypeClassification.GetFullMetadataName(declaringType.OriginalDefinition) != containingType)
                    {
                        return null;
                    }

                    TModel? model = analyze(argument, ctx.SemanticModel.Compilation);
                    return model;
                })
            .Where(static m => m is not null);
    }

    private static bool IsGenericInvocation(SyntaxNode node, string methodName)
    {
        if (node is not InvocationExpressionSyntax invocation)
        {
            return false;
        }

        SimpleNameSyntax? name = invocation.Expression switch
        {
            MemberAccessExpressionSyntax access => access.Name,
            MemberBindingExpressionSyntax binding => binding.Name,
            _ => null,
        };
        if (name is not GenericNameSyntax { TypeArgumentList.Arguments.Count: 1 })
        {
            return false;
        }

        bool isMethod = name.Identifier.ValueText == methodName;
        return isMethod;
    }

    private static ImmutableArray<TModel> DistinctByType<TModel>(
        ImmutableArray<TModel?> models,
        Func<TModel, string> getTypeName)
        where TModel : class
    {
        var modelByTypeName = new SortedDictionary<string, TModel>(StringComparer.Ordinal);
        foreach (TModel? model in models)
        {
            string typeName = getTypeName(model!);
            modelByTypeName[typeName] = model!;
        }

        return modelByTypeName.Values.ToImmutableArray();
    }

    private readonly record struct GeneratedModel(
        ImmutableArray<FactKindModel> Kinds,
        ImmutableArray<PartitionKeyModel> PartitionKeys,
        ImmutableArray<InputsModel> Inputs,
        ImmutableArray<OutputsModel> Outputs)
    {
        public bool IsEmpty => Kinds.Length + PartitionKeys.Length + Inputs.Length + Outputs.Length == 0;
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

    private static string Emit(GeneratedModel model)
    {
        ImmutableArray<FactKindModel> kinds = model.Kinds;
        ImmutableArray<PartitionKeyModel> partitionKeys = model.PartitionKeys;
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
                if (!nestedTypes.ContainsKey(nested.GlobalTypeName))
                {
                    nestedTypes[nested.GlobalTypeName] = nested;
                }
            }
        }

        List<ObjectModel> orderedNested = nestedTypes.Values
            .OrderBy(static n => n.GlobalTypeName, StringComparer.Ordinal)
            .ToList();

        // Deduplicate KeyShape definitions.
        var keyShapes = new Dictionary<string, KeyShapeEntry>(StringComparer.Ordinal);
        var kindKeyShapeMap = new Dictionary<string, KeyShapeEntry>(StringComparer.Ordinal);
        int keyIndex = 0;

        foreach (FactKindModel kind in kinds)
        {
            KeyMemberModel[] km = kind.Keys.AsImmutableArray().ToArray();
            string cacheKey;
            string keyTypeName;
            string idSuffix;
            bool isInPlace;
            if (km.Length == 1)
            {
                KeyMemberModel single = km[0];
                cacheKey = $"S|{single.GlobalTypeName}";
                keyTypeName = single.GlobalTypeName;
                idSuffix = TypeClassification.SanitizeIdentifier(single.GlobalTypeName);
                isInPlace = single.IsInPlace;
            }
            else
            {
                string memberTypes = string.Join(", ", km.Select(static k => k.GlobalTypeName));
                keyTypeName = $"({memberTypes})";
                cacheKey = $"M|{keyTypeName}";
                idSuffix = kind.Object.ShortName;
                isInPlace = false;
            }

            if (!keyShapes.TryGetValue(cacheKey, out KeyShapeEntry? entry))
            {
                string id = $"{keyIndex++}_{idSuffix}";
                entry = new KeyShapeEntry(
                    id: id,
                    keyTypeName: keyTypeName,
                    isInPlace: isInPlace,
                    members: km);
                keyShapes[cacheKey] = entry;
            }

            kindKeyShapeMap[kind.Object.GlobalTypeName] = entry;
        }

        // Emit FactShape<T> file classes.
        var factShapeNames = new Dictionary<string, string>(StringComparer.Ordinal);
        for (int i = 0; i < kinds.Length; i++)
        {
            FactKindModel kind = kinds[i];
            string shapeName = $"__FactsShape_{i}_{kind.Object.ShortName}";
            factShapeNames[kind.Object.GlobalTypeName] = shapeName;
            EmitFactShape(sb, shapeName, kind.Object);
        }

        // Emit NestedShape<T> file classes.
        var nestedShapeNames = new Dictionary<string, string>(StringComparer.Ordinal);
        for (int i = 0; i < orderedNested.Count; i++)
        {
            ObjectModel nested = orderedNested[i];
            string shapeName = $"__FactsNested_{i}_{nested.ShortName}";
            nestedShapeNames[nested.GlobalTypeName] = shapeName;
            EmitNestedShape(sb, shapeName, nested);
        }

        // Emit PartitionKeyShape<T> file classes.
        var partitionShapeNames = new Dictionary<string, string>(StringComparer.Ordinal);
        for (int i = 0; i < partitionKeys.Length; i++)
        {
            PartitionKeyModel pk = partitionKeys[i];
            string shapeName = $"__FactsPartitionKey_{i}_{pk.ShortName}";
            partitionShapeNames[pk.GlobalTypeName] = shapeName;
            EmitPartitionKeyShape(sb, shapeName, pk);
        }

        for (int i = 0; i < model.Outputs.Length; i++)
        {
            OutputsModel outputs = model.Outputs[i];
            string shapeName = GetOutputsShapeName(i, outputs);
            EmitOutputsShape(sb, shapeName, outputs);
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
            string shapeName = factShapeNames[kind.Object.GlobalTypeName];
            sb.AppendLine($"        global::FactsLib.Generated.FactShape<{kind.Object.GlobalTypeName}>.Register(new {shapeName}());");
        }

        foreach (ObjectModel nested in orderedNested)
        {
            string shapeName = nestedShapeNames[nested.GlobalTypeName];
            sb.AppendLine($"        global::FactsLib.Generated.NestedShape<{nested.GlobalTypeName}>.Register(new {shapeName}());");
        }

        foreach (PartitionKeyModel pk in partitionKeys)
        {
            string shapeName = partitionShapeNames[pk.GlobalTypeName];
            sb.AppendLine($"        global::FactsLib.Generated.PartitionKeyShape<{pk.GlobalTypeName}>.Register(new {shapeName}());");
        }

        for (int i = 0; i < model.Outputs.Length; i++)
        {
            OutputsModel outputs = model.Outputs[i];
            string shapeName = GetOutputsShapeName(i, outputs);
            sb.AppendLine($"        global::FactsLib.Generated.OutputsShape<{outputs.GlobalTypeName}>.Register(new {shapeName}());");
        }

        foreach (InputsModel inputs in model.Inputs)
        {
            string optional = ListNames(inputs, InputCount.Optional);
            string required = ListNames(inputs, InputCount.One);
            sb.AppendLine($"        global::FactsLib.Generated.InputsShape<{inputs.GlobalTypeName}>.Register(optional: [{optional}], required: [{required}]);");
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
        void AddAccessorGroup(ObjectModel obj)
        {
            if (obj.Extension.IsInReference || !emittedAccessors.Add(obj.GlobalTypeName))
            {
                return;
            }

            AddToGroup(
                ns: obj.Namespace,
                isPublic: obj.Extension.IsPublic,
                ownerKey: obj.Extension.OwnerKey,
                (builder, indent) =>
                {
                    EmitAccessorExtensions(builder, indent, obj);
                });
        }

        foreach (FactKindModel kind in kinds)
        {
            KeyShapeEntry keyEntry = kindKeyShapeMap[kind.Object.GlobalTypeName];
            AddToGroup(
                ns: kind.Object.Namespace,
                isPublic: kind.Object.Extension.IsPublic,
                ownerKey: kind.Object.Extension.OwnerKey,
                (builder, indent) =>
                {
                    EmitFactKeyExtensions(builder, indent, kind, keyEntry);
                });
            AddAccessorGroup(kind.Object);
        }

        foreach (ObjectModel nested in orderedNested)
        {
            AddAccessorGroup(nested);
        }

        foreach (InputsModel inputs in model.Inputs)
        {
            if (inputs.Extension.IsInReference)
            {
                continue;
            }

            AddToGroup(
                ns: inputs.Namespace,
                isPublic: inputs.Extension.IsPublic,
                ownerKey: inputs.Extension.OwnerKey,
                (builder, indent) =>
                {
                    EmitInputsExtensions(builder, indent, inputs);
                });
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

            string className = AccessorExtension.BuildClassName(group.Key.OwnerKey);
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
        ImmutableArray<LeafPropertyModel> leaves = obj.Leaves.AsImmutableArray();
        sb.AppendLine($"file sealed class {shapeName} : global::FactsLib.Generated.FactShape<{obj.GlobalTypeName}>");
        sb.AppendLine("{");
        EmitDeclare(sb, leaves, isPartitionKey: false);
        sb.AppendLine();
        EmitWrite(sb, obj.GlobalTypeName, leaves);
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

        ImmutableArray<CtorArgModel> inits = obj.InitMembers.AsImmutableArray();
        void EmitInitMembers()
        {
            foreach (CtorArgModel m in inits)
            {
                string escaped = TypeClassification.EscapeIdentifier(m.MemberName);
                sb.AppendLine($"{indent}    {escaped} = {ReadExpr(m)},");
            }
        }

        if (obj.UseObjectInitializer)
        {
            sb.AppendLine($"{indent}return new {obj.GlobalTypeName}");
            sb.AppendLine($"{indent}{{");
            EmitInitMembers();
            sb.AppendLine($"{indent}}};");
            return;
        }

        string args = string.Join(", ", obj.CtorArgs.AsImmutableArray().Select(ReadExpr));
        if (inits.Length == 0)
        {
            sb.AppendLine($"{indent}return new {obj.GlobalTypeName}({args});");
        }
        else
        {
            sb.AppendLine($"{indent}return new {obj.GlobalTypeName}({args})");
            sb.AppendLine($"{indent}{{");
            EmitInitMembers();
            sb.AppendLine($"{indent}}};");
        }
    }

    private static void EmitDeclare(
        StringBuilder sb,
        ImmutableArray<LeafPropertyModel> leaves,
        bool isPartitionKey)
    {
        sb.AppendLine("    public override void Declare(global::FactsLib.Generated.ShapeBuilder p)");
        sb.AppendLine("    {");
        foreach (LeafPropertyModel leaf in leaves)
        {
            if (!isPartitionKey && leaf.IsOptional)
            {
                sb.AppendLine($"        p.AddOptional<{leaf.GlobalTypeName}>(\"{leaf.FlatName}\");");
            }
            else
            {
                string flag = "global::FactsLib.PropertyFlags.None";
                if (isPartitionKey || leaf.IsKey)
                {
                    flag = "global::FactsLib.PropertyFlags.Key";
                }

                sb.AppendLine($"        p.Add<{leaf.GlobalTypeName}>(\"{leaf.FlatName}\", {flag});");
            }
        }

        sb.AppendLine("    }");
    }

    private static void EmitWrite(
        StringBuilder sb,
        string globalTypeName,
        ImmutableArray<LeafPropertyModel> leaves)
    {
        sb.AppendLine($"    public override void Write({globalTypeName} v, global::FactsLib.Generated.ShapeWriter t)");
        sb.AppendLine("    {");
        for (int i = 0; i < leaves.Length; i++)
        {
            string expr = BuildAccessExpression("v", leaves[i].AccessPath.AsImmutableArray());
            sb.AppendLine($"        t.Set({i}, {expr});");
        }

        sb.AppendLine("    }");
    }

    private static void EmitPartitionKeyShape(StringBuilder sb, string shapeName, PartitionKeyModel pk)
    {
        ImmutableArray<LeafPropertyModel> leaves = pk.Leaves.AsImmutableArray();
        sb.AppendLine($"file sealed class {shapeName} : global::FactsLib.Generated.PartitionKeyShape<{pk.GlobalTypeName}>");
        sb.AppendLine("{");
        EmitDeclare(sb, leaves, isPartitionKey: true);
        sb.AppendLine();
        EmitWrite(sb, pk.GlobalTypeName, leaves);
        sb.AppendLine("}");
        sb.AppendLine();
    }

    private static string GetOutputsShapeName(int index, OutputsModel outputs) =>
        $"__FactsOutputs_{index}_{outputs.ShortName}";

    private static void EmitOutputsShape(StringBuilder sb, string shapeName, OutputsModel outputs)
    {
        static string GetMethod(OutputMemberModel member) => $"Add{member.Count}";

        sb.AppendLine($"file sealed class {shapeName} : global::FactsLib.Generated.OutputsShape<{outputs.GlobalTypeName}>");
        sb.AppendLine("{");
        sb.AppendLine("    public override void Declare(global::FactsLib.Generated.OutputsBuilder o)");
        sb.AppendLine("    {");
        foreach (OutputMemberModel member in outputs.Members)
        {
            sb.AppendLine($"        o.{GetMethod(member)}<{member.GlobalTypeName}>();");
        }

        sb.AppendLine("    }");
        sb.AppendLine();
        sb.AppendLine($"    public override void Write({outputs.GlobalTypeName} v, global::FactsLib.Generated.OutputsWriter t)");
        sb.AppendLine("    {");
        if (outputs.IsReferenceType)
        {
            sb.AppendLine("        global::System.ArgumentNullException.ThrowIfNull(v);");
        }

        foreach (OutputMemberModel member in outputs.Members)
        {
            string name = TypeClassification.EscapeIdentifier(member.Name);
            sb.AppendLine($"        t.{GetMethod(member)}<{member.GlobalTypeName}>(v.{name});");
        }

        sb.AppendLine("    }");
        sb.AppendLine("}");
        sb.AppendLine();
    }

    private static string ListNames(InputsModel inputs, InputCount count)
    {
        IEnumerable<string> names = inputs.Members
            .Where(member => member.Count == count)
            .Select(static member => $"\"{member.Name}\"");
        return string.Join(", ", names);
    }

    private static void EmitInputsExtensions(StringBuilder sb, string indent, InputsModel inputs)
    {
        sb.AppendLine($"{indent}extension(global::FactsLib.Inputs<{inputs.GlobalTypeName}> i)");
        sb.AppendLine($"{indent}{{");
        foreach (InputMemberModel member in inputs.Members)
        {
            string accessibility = inputs.Extension.IsPublic && member.IsPublic ? "public" : "internal";
            string name = TypeClassification.EscapeIdentifier(member.Name);
            string type = member.GlobalTypeName;
            (string summary, string readType, string method) = member.Count switch
            {
                InputCount.Set => (
                    "Reads the facts of the set in place, until the chunk ends.",
                    $"global::FactsLib.FactCollection<{type}>",
                    "GetInputSet"),
                InputCount.Optional => (
                    "Reads the input in place, until the chunk ends. It is <c>null</c> if the job found nothing.",
                    $"global::FactsLib.Accessor<{type}>?",
                    "FindInput"),
                _ => (
                    "Reads the input in place, until the chunk ends.",
                    $"global::FactsLib.Accessor<{type}>",
                    "GetInput"),
            };
            sb.AppendLine($"{indent}    /// <summary>{summary}</summary>");
            sb.AppendLine($"{indent}    {accessibility} {readType} {name} => global::FactsLib.Generated.Parts.{method}<{inputs.GlobalTypeName}, {type}>(i, \"{member.Name}\");");
        }

        sb.AppendLine($"{indent}}}");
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
                string expr = BuildKeyAccessExpression("k", single, leaves[i]);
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
                    string expr = BuildKeyAccessExpression(itemExpr, member, leaves[i]);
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
                string value = "k";
                if (single.IsNested)
                {
                    string getter = leaf.IsInPlace ? "GetAccessorAt" : "GetValueAt";
                    value = $"global::FactsLib.Generated.Parts.{getter}<{entry.KeyTypeName}, {leaf.GlobalTypeName}>(k, {i})";
                }

                if (leaf.IsInPlace)
                {
                    sb.AppendLine($"        t.SetAccessor<{leaf.GlobalTypeName}>({i}, {value});");
                }
                else
                {
                    sb.AppendLine($"        t.Set({i}, {value});");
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

        void EmitNewKey(bool inPlace, string keyTypeName)
        {
            string parameters;
            string argument;
            if (km.Length == 1)
            {
                KeyMemberModel single = km[0];
                string paramType = inPlace ? keyTypeName : single.GlobalTypeName;
                parameters = $"{paramType} {single.ParamName}";
                argument = single.ParamName;
            }
            else
            {
                string tupleItems = string.Join(", ", km.Select(static k => k.ParamName));
                parameters = string.Join(", ", km.Select(static k => $"{k.GlobalTypeName} {k.ParamName}"));
                argument = $"({tupleItems})";
            }

            string shapeClassName = inPlace ? keyEntry.InPlaceClassName : keyEntry.ShapeClassName;
            bool newKeyPublic = kind.Object.Extension.IsPublic && km.All(static k => k.IsPublic);
            string newKeyAccessibility = newKeyPublic ? "public" : "internal";
            sb.AppendLine($"{indent}    {newKeyAccessibility} static global::FactsLib.FactKey<{factType}, {keyTypeName}> NewKey({parameters})");
            sb.AppendLine($"{indent}        => global::FactsLib.Generated.Parts.NewKey<{factType}, {keyTypeName}>({argument}, {shapeClassName}.Shape);");
        }

        sb.AppendLine($"{indent}extension({factType})");
        sb.AppendLine($"{indent}{{");
        EmitNewKey(inPlace: false, keyTypeName: keyEntry.KeyTypeName);
        if (keyEntry.IsInPlace)
        {
            string accessorKeyType = $"global::FactsLib.Accessor<{keyEntry.KeyTypeName}>";
            EmitNewKey(inPlace: true, keyTypeName: accessorKeyType);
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
            string propType = member.GlobalTypeName;
            if (member.IsInPlace)
            {
                propType = $"global::FactsLib.Accessor<{propType}>";
            }
            if (member.IsOptional)
            {
                propType = $"{propType}?";
            }

            string getter;
            if (member.IsInPlace)
            {
                getter = member.IsOptional ? "GetOptionalAccessorAt" : "GetAccessorAt";
            }
            else
            {
                getter = member.IsOptional ? "GetOptionalValueAt" : "GetValueAt";
            }

            string memberAccessibility = obj.Extension.IsPublic && member.IsPublic ? "public" : "internal";
            sb.AppendLine($"{indent}    {memberAccessibility} {propType} {propName} => global::FactsLib.Generated.Parts.{getter}<{obj.GlobalTypeName}, {member.GlobalTypeName}>(a, {member.LeafStartIndex});");
        }

        sb.AppendLine($"{indent}}}");
    }

    private static string BuildKeyAccessExpression(
        string root,
        KeyMemberModel member,
        LeafPropertyModel leaf)
    {
        if (!member.IsNested)
        {
            return root;
        }

        return BuildAccessExpression(root, leaf.AccessPath.AsImmutableArray());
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
