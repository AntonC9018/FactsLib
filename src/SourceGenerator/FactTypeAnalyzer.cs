using System.Collections.Immutable;
using FactsLib.Shared;
using Microsoft.CodeAnalysis;
using SourceGeneration.Extensions;
using SourceGeneration.Helpers;

namespace FactsLib.SourceGenerator;

internal readonly record struct FactKindAnalysisResult(
    FactKindModel? Model,
    ImmutableArray<Diagnostic> Diagnostics);

internal readonly record struct ObjectBuildResult(
    ObjectModel? Model,
    bool HasError);

internal static class FactTypeAnalyzer
{
    private const int MaxNestingDepth = 32;

    public static FactKindAnalysisResult AnalyzeFactKind(INamedTypeSymbol type)
    {
        var diagnostics = ImmutableArray.CreateBuilder<Diagnostic>();

        bool isInvalid = false;
        Location typeLocation = type.Locations.FirstOrDefault() ?? Location.None;
        if (TypeClassification.HasTypeParameters(type))
        {
            diagnostics.Add(Diagnostic.Create(
                FactsDiagnostics.InvalidFactKind,
                typeLocation,
                type.Name,
                "generic types and types nested inside generic types are not supported"));
            isInvalid = true;
        }

        if (type.IsAbstract || type.IsStatic || type.TypeKind is not (TypeKind.Class or TypeKind.Struct))
        {
            diagnostics.Add(Diagnostic.Create(
                FactsDiagnostics.InvalidFactKind,
                typeLocation,
                type.Name,
                "type must be a non-abstract class or struct"));
            isInvalid = true;
        }

        if (type.IsRefLikeType)
        {
            diagnostics.Add(Diagnostic.Create(
                FactsDiagnostics.InvalidFactKind,
                typeLocation,
                type.Name,
                "ref struct types are not supported"));
            isInvalid = true;
        }

        if (!TypeClassification.IsAccessible(type))
        {
            diagnostics.Add(Diagnostic.Create(
                FactsDiagnostics.InvalidFactKind,
                typeLocation,
                type.Name,
                "type and all containing types must be public or internal"));
            isInvalid = true;
        }

        if (isInvalid)
        {
            return new FactKindAnalysisResult(null, diagnostics.ToImmutable());
        }

        var nestedTypes = new Dictionary<string, ObjectModel>(StringComparer.Ordinal);
        var ancestors = new HashSet<INamedTypeSymbol>(SymbolEqualityComparer.Default)
        {
            type,
        };

        ObjectBuildResult build = BuildObjectModel(
            type,
            isFactKind: true,
            ancestors,
            nestedTypes,
            diagnostics,
            out ImmutableArray<KeyMemberModel> keys);

        bool hasError = build.HasError;
        if (!hasError && keys.Length == 0)
        {
            diagnostics.Add(Diagnostic.Create(
                FactsDiagnostics.MissingFactKey,
                typeLocation,
                type.Name));
            hasError = true;
        }

        if (hasError || build.Model is null)
        {
            return new FactKindAnalysisResult(null, diagnostics.ToImmutable());
        }

        ImmutableArray<ObjectModel> orderedNested = nestedTypes.Values
            .OrderBy(static n => n.MetadataKey, StringComparer.Ordinal)
            .ToImmutableArray();

        var model = new FactKindModel(
            build.Model,
            keys.AsEquatableArray(),
            orderedNested.AsEquatableArray());
        return new FactKindAnalysisResult(model, diagnostics.ToImmutable());
    }

    public static PartitionKeyModel? AnalyzePartitionKey(ITypeSymbol type)
    {
        ITypeSymbol underlying = TypeClassification.UnwrapNullableType(type).Underlying;
        if (underlying.IsRefLikeType || !TypeClassification.IsAccessible(underlying))
        {
            return null;
        }

        string metadataKey = TypeClassification.GetMetadataKey(underlying);
        string globalTypeName = TypeClassification.GetGlobalTypeName(underlying);
        string shortName = TypeClassification.SanitizeIdentifier(underlying.Name);

        LeafKind leafKind = TypeClassification.GetLeafKind(underlying);
        if (leafKind != LeafKind.None)
        {
            var leaf = new LeafPropertyModel(
                FlatName: "Value",
                GlobalTypeName: globalTypeName,
                IsInPlace: leafKind == LeafKind.InPlace,
                IsOptional: false,
                IsKey: true,
                AccessPath: ImmutableArray<AccessStepModel>.Empty.AsEquatableArray());
            return new PartitionKeyModel(
                MetadataKey: metadataKey,
                ShortName: shortName,
                GlobalTypeName: globalTypeName,
                Leaves: ImmutableArray.Create(leaf).AsEquatableArray());
        }

        if (underlying is not INamedTypeSymbol named || !TypeClassification.IsNestedCompositeCandidate(named))
        {
            return null;
        }

        var diagnostics = ImmutableArray.CreateBuilder<Diagnostic>();
        var nestedTypes = new Dictionary<string, ObjectModel>(StringComparer.Ordinal);
        var ancestors = new HashSet<INamedTypeSymbol>(SymbolEqualityComparer.Default)
        {
            named,
        };

        ObjectBuildResult build = BuildObjectModel(
            named,
            isFactKind: false,
            ancestors,
            nestedTypes,
            diagnostics,
            out _);

        if (build.HasError || build.Model is null || build.Model.Leaves.Length == 0)
        {
            return null;
        }

        if (build.Model.Leaves.Any(static l => l.IsOptional || l.GlobalTypeName == "global::FactsLib.FileContent"))
        {
            return null;
        }

        ImmutableArray<LeafPropertyModel> keyLeaves = build.Model.Leaves
            .Select(static l => l with
            {
                IsKey = true,
            })
            .ToImmutableArray();

        return new PartitionKeyModel(
            MetadataKey: metadataKey,
            ShortName: shortName,
            GlobalTypeName: globalTypeName,
            Leaves: keyLeaves.AsEquatableArray());
    }

    private sealed class CollectedMember
    {
        public CollectedMember(
            string name,
            ITypeSymbol type,
            bool isOptional,
            bool isKey,
            bool isSettable,
            bool isRequired,
            bool isFromCtor,
            Location location,
            ISymbol symbol)
        {
            Name = name;
            Type = type;
            IsOptional = isOptional;
            IsKey = isKey;
            IsSettable = isSettable;
            IsRequired = isRequired;
            IsFromCtor = isFromCtor;
            Location = location;
            Symbol = symbol;
        }

        public string Name { get; }
        public ITypeSymbol Type { get; }
        public bool IsOptional { get; }
        public bool IsKey { get; }
        public bool IsSettable { get; }
        public bool IsRequired { get; }
        public bool IsFromCtor { get; }
        public Location Location { get; }
        public ISymbol Symbol { get; }
    }

    private readonly record struct MemberFlags(bool IsInPlace, bool IsOptional, int LeafStartIndex);

    private sealed class MemberCandidate
    {
        public MemberCandidate(
            string name,
            ITypeSymbol type,
            bool isOptional,
            bool isKey,
            bool isSettable,
            bool isRequired,
            Location location,
            ISymbol symbol)
        {
            Name = name;
            Type = type;
            IsOptional = isOptional;
            IsKey = isKey;
            IsSettable = isSettable;
            IsRequired = isRequired;
            Location = location;
            Symbol = symbol;
        }

        public string Name { get; }
        public ITypeSymbol Type { get; }
        public bool IsOptional { get; }
        public bool IsKey { get; }
        public bool IsSettable { get; }
        public bool IsRequired { get; }
        public Location Location { get; }
        public ISymbol Symbol { get; }
    }

    private static ObjectBuildResult BuildObjectModel(
        INamedTypeSymbol type,
        bool isFactKind,
        HashSet<INamedTypeSymbol> ancestors,
        Dictionary<string, ObjectModel> nestedTypes,
        ImmutableArray<Diagnostic>.Builder diagnostics,
        out ImmutableArray<KeyMemberModel> keyMembers)
    {
        bool hasError = false;
        var keyBuilder = ImmutableArray.CreateBuilder<KeyMemberModel>();

        IMethodSymbol? chosenCtor = SelectBestConstructor(
            type,
            out List<CollectedMember> collected,
            out List<string> ctorArgNames,
            out bool useObjectInitializer);

        IMethodSymbol? parameterlessCtor = null;
        if (useObjectInitializer && !TryGetAccessibleParameterlessConstructor(type, out parameterlessCtor))
        {
            Location location = type.Locations.FirstOrDefault() ?? Location.None;
            diagnostics.Add(Diagnostic.Create(
                FactsDiagnostics.NoAccessibleConstructor,
                location,
                type.Name));
            keyMembers = ImmutableArray<KeyMemberModel>.Empty;
            return new ObjectBuildResult(null, HasError: true);
        }

        IMethodSymbol? effectiveCtor = useObjectInitializer ? parameterlessCtor : chosenCtor;
        bool setsRequiredMembers = effectiveCtor is not null
            && TypeClassification.HasAttribute(effectiveCtor, MetadataNames.SetsRequiredMembersAttribute);

        var memberModels = ImmutableArray.CreateBuilder<MemberModel>();
        var leafModels = ImmutableArray.CreateBuilder<LeafPropertyModel>();
        var ctorArgs = ImmutableArray.CreateBuilder<CtorArgModel>();
        var initMembers = ImmutableArray.CreateBuilder<CtorArgModel>();
        var memberByName = new Dictionary<string, MemberFlags>(StringComparer.Ordinal);
        var usedKeyParamNames = new HashSet<string>(StringComparer.Ordinal);

        foreach (CollectedMember member in collected)
        {
            UnwrappedType unwrapped = TypeClassification.UnwrapNullableType(member.Type);
            bool isOptional = member.IsOptional || unwrapped.IsOptional;
            string memberGlobalType = TypeClassification.GetGlobalTypeName(unwrapped.Underlying);
            int leafStart = leafModels.Count;

            if (isFactKind && member.IsKey)
            {
                if (isOptional)
                {
                    diagnostics.Add(Diagnostic.Create(
                        FactsDiagnostics.OptionalFactKey,
                        member.Location,
                        member.Name,
                        type.Name));
                    hasError = true;
                }

                if (TypeClassification.IsFileContent(unwrapped.Underlying))
                {
                    diagnostics.Add(Diagnostic.Create(
                        FactsDiagnostics.FileContentFactKey,
                        member.Location,
                        member.Name,
                        type.Name));
                    hasError = true;
                }
            }

            LeafKind leafKind = TypeClassification.GetLeafKind(unwrapped.Underlying);
            bool isAccessibleLeaf = false;
            if (leafKind != LeafKind.None && !unwrapped.Underlying.IsRefLikeType)
            {
                isAccessibleLeaf = TypeClassification.IsAccessible(unwrapped.Underlying);
            }

            if (isAccessibleLeaf)
            {
                bool isInPlace = leafKind == LeafKind.InPlace;
                var step = new AccessStepModel(member.Name, isOptional);
                var leaf = new LeafPropertyModel(
                    FlatName: member.Name,
                    GlobalTypeName: memberGlobalType,
                    IsInPlace: isInPlace,
                    IsOptional: isOptional,
                    IsKey: member.IsKey,
                    AccessPath: ImmutableArray.Create(step).AsEquatableArray());
                leafModels.Add(leaf);

                var model = new MemberModel(
                    Name: member.Name,
                    GlobalTypeName: memberGlobalType,
                    IsOptional: isOptional,
                    IsInPlace: isInPlace,
                    IsNested: false,
                    IsKey: member.IsKey,
                    LeafStartIndex: leafStart,
                    LeafCount: 1);
                memberModels.Add(model);
                memberByName[member.Name] = new MemberFlags(
                    IsInPlace: isInPlace,
                    IsOptional: isOptional,
                    LeafStartIndex: leafStart);

                if (isFactKind && member.IsKey)
                {
                    string paramName = AllocateUniqueParameterName(member.Name, usedKeyParamNames);
                    EquatableArray<LeafPropertyModel> singleLeaf = ImmutableArray
                        .Create(leaf)
                        .AsEquatableArray();
                    keyBuilder.Add(new KeyMemberModel(
                        MemberName: member.Name,
                        ParamName: paramName,
                        GlobalTypeName: memberGlobalType,
                        IsInPlace: isInPlace,
                        IsNested: false,
                        Leaves: singleLeaf));
                }
            }
            else if (unwrapped.Underlying is INamedTypeSymbol nestedSymbol
                && TypeClassification.IsNestedCompositeCandidate(nestedSymbol))
            {
                if (ancestors.Count >= MaxNestingDepth || !ancestors.Add(nestedSymbol))
                {
                    string shortTypeName = TypeClassification.GetShortTypeName(member.Type);
                    diagnostics.Add(Diagnostic.Create(
                        FactsDiagnostics.UnsupportedPropertyType,
                        member.Location,
                        member.Name,
                        type.Name,
                        shortTypeName));
                    hasError = true;
                    continue;
                }

                ObjectBuildResult nestedBuild = BuildObjectModel(
                    nestedSymbol,
                    isFactKind: false,
                    ancestors,
                    nestedTypes,
                    diagnostics,
                    out _);
                ancestors.Remove(nestedSymbol);

                if (nestedBuild.HasError || nestedBuild.Model is null)
                {
                    hasError = true;
                    continue;
                }

                ObjectModel nestedModel = nestedBuild.Model;
                if (nestedModel.Leaves.Length == 0)
                {
                    string shortTypeName = TypeClassification.GetShortTypeName(member.Type);
                    diagnostics.Add(Diagnostic.Create(
                        FactsDiagnostics.UnsupportedPropertyType,
                        member.Location,
                        member.Name,
                        type.Name,
                        shortTypeName));
                    hasError = true;
                    continue;
                }

                nestedTypes[nestedModel.MetadataKey] = nestedModel;

                var keyLeaves = ImmutableArray.CreateBuilder<LeafPropertyModel>();
                foreach (LeafPropertyModel nestedLeaf in nestedModel.Leaves)
                {
                    bool leafOptional = isOptional || nestedLeaf.IsOptional;
                    if (isFactKind && member.IsKey)
                    {
                        if (nestedLeaf.IsOptional)
                        {
                            string nestedLeafName = $"{member.Name}.{nestedLeaf.FlatName}";
                            diagnostics.Add(Diagnostic.Create(
                                FactsDiagnostics.OptionalFactKey,
                                member.Location,
                                nestedLeafName,
                                type.Name));
                            hasError = true;
                        }

                        if (nestedLeaf.GlobalTypeName == "global::FactsLib.FileContent")
                        {
                            string nestedLeafName = $"{member.Name}.{nestedLeaf.FlatName}";
                            diagnostics.Add(Diagnostic.Create(
                                FactsDiagnostics.FileContentFactKey,
                                member.Location,
                                nestedLeafName,
                                type.Name));
                            hasError = true;
                        }
                    }

                    var pathBuilder = ImmutableArray.CreateBuilder<AccessStepModel>(nestedLeaf.AccessPath.Length + 1);
                    pathBuilder.Add(new AccessStepModel(member.Name, isOptional));
                    pathBuilder.AddRange(nestedLeaf.AccessPath.AsImmutableArray());

                    var flatLeaf = new LeafPropertyModel(
                        FlatName: $"{member.Name}.{nestedLeaf.FlatName}",
                        GlobalTypeName: nestedLeaf.GlobalTypeName,
                        IsInPlace: nestedLeaf.IsInPlace,
                        IsOptional: leafOptional,
                        IsKey: member.IsKey,
                        AccessPath: pathBuilder.ToImmutable().AsEquatableArray());
                    leafModels.Add(flatLeaf);
                    if (isFactKind && member.IsKey)
                    {
                        keyLeaves.Add(nestedLeaf with
                        {
                            IsKey = true,
                        });
                    }
                }

                var model = new MemberModel(
                    Name: member.Name,
                    GlobalTypeName: memberGlobalType,
                    IsOptional: isOptional,
                    IsInPlace: true,
                    IsNested: true,
                    IsKey: member.IsKey,
                    LeafStartIndex: leafStart,
                    LeafCount: nestedModel.Leaves.Length);
                memberModels.Add(model);
                memberByName[member.Name] = new MemberFlags(
                    IsInPlace: true,
                    IsOptional: isOptional,
                    LeafStartIndex: leafStart);

                if (isFactKind && member.IsKey)
                {
                    string paramName = AllocateUniqueParameterName(member.Name, usedKeyParamNames);
                    keyBuilder.Add(new KeyMemberModel(
                        MemberName: member.Name,
                        ParamName: paramName,
                        GlobalTypeName: memberGlobalType,
                        IsInPlace: true,
                        IsNested: true,
                        Leaves: keyLeaves.ToImmutable().AsEquatableArray()));
                }
            }
            else
            {
                string shortTypeName = TypeClassification.GetShortTypeName(member.Type);
                diagnostics.Add(Diagnostic.Create(
                    FactsDiagnostics.UnsupportedPropertyType,
                    member.Location,
                    member.Name,
                    type.Name,
                    shortTypeName));
                hasError = true;
            }
        }

        var initializedSymbols = new HashSet<ISymbol>(SymbolEqualityComparer.Default);
        if (!useObjectInitializer && chosenCtor is not null)
        {
            foreach (string argName in ctorArgNames)
            {
                if (memberByName.TryGetValue(argName, out MemberFlags info))
                {
                    ctorArgs.Add(new CtorArgModel(
                        MemberName: argName,
                        IsInPlace: info.IsInPlace,
                        IsOptional: info.IsOptional,
                        LeafStartIndex: info.LeafStartIndex));
                }
            }

            foreach (CollectedMember member in collected)
            {
                if (!member.IsSettable)
                {
                    continue;
                }

                bool keepInCtorOnly = setsRequiredMembers || !member.IsRequired;
                if (member.IsFromCtor && keepInCtorOnly)
                {
                    continue;
                }

                if (memberByName.TryGetValue(member.Name, out MemberFlags info))
                {
                    initMembers.Add(new CtorArgModel(
                        MemberName: member.Name,
                        IsInPlace: info.IsInPlace,
                        IsOptional: info.IsOptional,
                        LeafStartIndex: info.LeafStartIndex));
                    initializedSymbols.Add(member.Symbol);
                }
            }
        }
        else
        {
            foreach (CollectedMember member in collected)
            {
                if (!member.IsSettable)
                {
                    continue;
                }

                if (memberByName.TryGetValue(member.Name, out MemberFlags info))
                {
                    initMembers.Add(new CtorArgModel(
                        MemberName: member.Name,
                        IsInPlace: info.IsInPlace,
                        IsOptional: info.IsOptional,
                        LeafStartIndex: info.LeafStartIndex));
                    initializedSymbols.Add(member.Symbol);
                }
            }
        }

        if (!hasError && !setsRequiredMembers)
        {
            if (HasMissingRequiredMember(type, initializedSymbols))
            {
                Location location = type.Locations.FirstOrDefault() ?? Location.None;
                diagnostics.Add(Diagnostic.Create(
                    FactsDiagnostics.NoAccessibleConstructor,
                    location,
                    type.Name));
                hasError = true;
            }
        }

        keyMembers = keyBuilder.ToImmutable();

        if (hasError)
        {
            return new ObjectBuildResult(null, HasError: true);
        }

        string metadataKey = TypeClassification.GetMetadataKey(type);
        string shortName = TypeClassification.SanitizeIdentifier(type.Name);
        string globalTypeName = TypeClassification.GetGlobalTypeName(type);
        string ns = TypeClassification.GetNamespace(type);
        bool isPublic = type.GetEffectiveAccessibility() == Accessibility.Public;

        var result = new ObjectModel(
            MetadataKey: metadataKey,
            ShortName: shortName,
            GlobalTypeName: globalTypeName,
            Namespace: ns,
            IsPublic: isPublic,
            UseObjectInitializer: useObjectInitializer,
            CtorArgs: ctorArgs.ToImmutable().AsEquatableArray(),
            InitMembers: initMembers.ToImmutable().AsEquatableArray(),
            Members: memberModels.ToImmutable().AsEquatableArray(),
            Leaves: leafModels.ToImmutable().AsEquatableArray());

        return new ObjectBuildResult(result, HasError: false);
    }

    private static string AllocateUniqueParameterName(string memberName, HashSet<string> usedNames)
    {
        string baseName = TypeClassification.ToParameterName(memberName);
        if (usedNames.Add(baseName))
        {
            return baseName;
        }

        int suffix = 1;
        string candidate = $"{baseName}_{suffix}";
        while (!usedNames.Add(candidate))
        {
            suffix++;
            candidate = $"{baseName}_{suffix}";
        }

        return candidate;
    }

    private static bool TryGetAccessibleParameterlessConstructor(
        INamedTypeSymbol type,
        out IMethodSymbol? ctor)
    {
        if (type.IsValueType)
        {
            foreach (IMethodSymbol candidate in type.InstanceConstructors)
            {
                if (!candidate.IsImplicitlyDeclared && candidate.Parameters.Length == 0)
                {
                    if (TypeClassification.IsAccessible(candidate.DeclaredAccessibility))
                    {
                        ctor = candidate;
                        return true;
                    }

                    ctor = null;
                    return false;
                }
            }

            ctor = null;
            return true;
        }

        foreach (IMethodSymbol candidate in type.InstanceConstructors)
        {
            if (candidate.Parameters.Length == 0 && TypeClassification.IsAccessible(candidate.DeclaredAccessibility))
            {
                ctor = candidate;
                return true;
            }
        }

        ctor = null;
        return false;
    }

    private static bool HasMissingRequiredMember(
        INamedTypeSymbol type,
        HashSet<ISymbol> initializedSymbols)
    {
        for (INamedTypeSymbol? current = type;
            current is not null && current.SpecialType is not (SpecialType.System_Object or SpecialType.System_ValueType);
            current = current.BaseType)
        {
            foreach (ISymbol member in current.GetMembers())
            {
                if (member is IPropertySymbol { IsRequired: true, IsStatic: false } prop)
                {
                    if (prop.IsOverride && prop.OverriddenProperty is { IsRequired: true })
                    {
                        continue;
                    }

                    if (!initializedSymbols.Contains(prop))
                    {
                        return true;
                    }
                }
                else if (member is IFieldSymbol { IsRequired: true, IsStatic: false } field)
                {
                    if (!initializedSymbols.Contains(field))
                    {
                        return true;
                    }
                }
            }
        }

        return false;
    }

    private static IMethodSymbol? SelectBestConstructor(
        INamedTypeSymbol type,
        out List<CollectedMember> collected,
        out List<string> ctorArgNames,
        out bool useObjectInitializer)
    {
        List<MemberCandidate> properties = GetReadableCandidateProperties(type, includeFields: true);

        var ctorKeyMembers = new HashSet<ISymbol>(SymbolEqualityComparer.Default);
        IMethodSymbol? bestCtor = null;
        int bestMatchCount = -1;

        foreach (IMethodSymbol ctor in type.InstanceConstructors)
        {
            if (ctor.IsImplicitlyDeclared && ctor.Parameters.Length == 0)
            {
                continue;
            }

            if (!TypeClassification.IsAccessible(ctor.DeclaredAccessibility))
            {
                continue;
            }

            if (ctor.Parameters.Length == 0)
            {
                continue;
            }

            // Skip record copy constructor (takes single parameter of declaring type).
            if (type.IsRecord && ctor.Parameters.Length == 1)
            {
                bool isCopyCtor = SymbolEqualityComparer.Default.Equals(ctor.Parameters[0].Type, type);
                if (isCopyCtor)
                {
                    continue;
                }
            }

            bool allMatch = true;
            foreach (IParameterSymbol param in ctor.Parameters)
            {
                MemberCandidate? matched = FindMatchingMember(param, properties);
                if (matched is null)
                {
                    allMatch = false;
                    continue;
                }

                if (TypeClassification.HasAttribute(param, MetadataNames.FactKeyAttribute))
                {
                    ctorKeyMembers.Add(matched.Symbol);
                }
            }

            if (allMatch && ctor.Parameters.Length > bestMatchCount)
            {
                bestMatchCount = ctor.Parameters.Length;
                bestCtor = ctor;
            }
        }

        collected = new List<CollectedMember>();
        ctorArgNames = new List<string>();
        var seen = new HashSet<string>(StringComparer.Ordinal);

        if (bestCtor is not null)
        {
            useObjectInitializer = false;
            foreach (IParameterSymbol param in bestCtor.Parameters)
            {
                MemberCandidate matched = FindMatchingMember(param, properties)!;
                ctorArgNames.Add(matched.Name);
                if (!seen.Add(matched.Name))
                {
                    continue;
                }

                bool isKey = matched.IsKey
                    || ctorKeyMembers.Contains(matched.Symbol)
                    || TypeClassification.HasAttribute(param, MetadataNames.FactKeyAttribute);
                bool isOptional = matched.IsOptional || param.NullableAnnotation == NullableAnnotation.Annotated;
                Location location = param.Locations.FirstOrDefault() ?? matched.Location;
                collected.Add(new CollectedMember(
                    name: matched.Name,
                    type: matched.Type,
                    isOptional: isOptional,
                    isKey: isKey,
                    isSettable: matched.IsSettable,
                    isRequired: matched.IsRequired,
                    isFromCtor: true,
                    location: location,
                    symbol: matched.Symbol));
            }

            foreach (MemberCandidate candidate in properties)
            {
                if (seen.Contains(candidate.Name) || !candidate.IsSettable)
                {
                    continue;
                }

                seen.Add(candidate.Name);
                bool isKey = candidate.IsKey || ctorKeyMembers.Contains(candidate.Symbol);
                collected.Add(new CollectedMember(
                    name: candidate.Name,
                    type: candidate.Type,
                    isOptional: candidate.IsOptional,
                    isKey: isKey,
                    isSettable: candidate.IsSettable,
                    isRequired: candidate.IsRequired,
                    isFromCtor: false,
                    location: candidate.Location,
                    symbol: candidate.Symbol));
            }
        }
        else
        {
            useObjectInitializer = true;
            foreach (MemberCandidate candidate in properties)
            {
                if (!candidate.IsSettable)
                {
                    continue;
                }

                seen.Add(candidate.Name);
                bool isKey = candidate.IsKey || ctorKeyMembers.Contains(candidate.Symbol);
                collected.Add(new CollectedMember(
                    name: candidate.Name,
                    type: candidate.Type,
                    isOptional: candidate.IsOptional,
                    isKey: isKey,
                    isSettable: candidate.IsSettable,
                    isRequired: candidate.IsRequired,
                    isFromCtor: false,
                    location: candidate.Location,
                    symbol: candidate.Symbol));
            }
        }

        return bestCtor;
    }

    private static MemberCandidate? FindMatchingMember(
        IParameterSymbol param,
        List<MemberCandidate> members)
    {
        if (param.RefKind is not (RefKind.None or RefKind.In))
        {
            return null;
        }

        // Prefer an exact case-sensitive match first.
        foreach (MemberCandidate member in members)
        {
            if (string.Equals(member.Name, param.Name, StringComparison.Ordinal)
                && SymbolEqualityComparer.Default.Equals(param.Type, member.Type))
            {
                return member;
            }
        }

        // Otherwise allow a unique case-insensitive match.
        MemberCandidate? match = null;
        foreach (MemberCandidate member in members)
        {
            if (string.Equals(member.Name, param.Name, StringComparison.OrdinalIgnoreCase)
                && SymbolEqualityComparer.Default.Equals(param.Type, member.Type))
            {
                if (match is not null)
                {
                    return null;
                }

                match = member;
            }
        }

        return match;
    }

    private static List<MemberCandidate> GetReadableCandidateProperties(INamedTypeSymbol type, bool includeFields)
    {
        var result = new List<MemberCandidate>();
        var indexByName = new Dictionary<string, int>(StringComparer.Ordinal);

        void AddOrReplace(MemberCandidate candidate)
        {
            if (indexByName.TryGetValue(candidate.Name, out int existingIndex))
            {
                result[existingIndex] = candidate;
            }
            else
            {
                indexByName[candidate.Name] = result.Count;
                result.Add(candidate);
            }
        }

        // Walk hierarchy from base to derived so base members precede derived members
        // and hiding ('new') members on derived types replace base members.
        var hierarchy = new Stack<INamedTypeSymbol>();
        for (INamedTypeSymbol? current = type;
            current is not null && current.SpecialType is not (SpecialType.System_Object or SpecialType.System_ValueType);
            current = current.BaseType)
        {
            hierarchy.Push(current);
        }

        while (hierarchy.Count > 0)
        {
            INamedTypeSymbol current = hierarchy.Pop();

            foreach (ISymbol member in current.GetMembers())
            {
                if (member is IPropertySymbol prop)
                {
                    if (prop.IsStatic || prop.IsIndexer || prop.IsImplicitlyDeclared)
                    {
                        continue;
                    }

                    if (prop.Name == "EqualityContract" && type.IsRecord)
                    {
                        continue;
                    }

                    if (prop.GetMethod is not { DeclaredAccessibility: Accessibility.Public or Accessibility.Internal })
                    {
                        continue;
                    }

                    bool isSettable = prop.SetMethod is { DeclaredAccessibility: Accessibility.Public or Accessibility.Internal };
                    bool isKey = TypeClassification.HasAttribute(prop, MetadataNames.FactKeyAttribute);
                    bool isOptional = prop.NullableAnnotation == NullableAnnotation.Annotated;

                    if (prop.IsOverride)
                    {
                        if (indexByName.TryGetValue(prop.Name, out int existingIndex))
                        {
                            MemberCandidate existing = result[existingIndex];
                            Location location = existing.Location;
                            if (isKey && !existing.IsKey)
                            {
                                location = prop.Locations.FirstOrDefault() ?? existing.Location;
                            }

                            result[existingIndex] = new MemberCandidate(
                                name: existing.Name,
                                type: existing.Type,
                                isOptional: isOptional,
                                isKey: existing.IsKey || isKey,
                                isSettable: existing.IsSettable || isSettable,
                                isRequired: existing.IsRequired || prop.IsRequired,
                                location: location,
                                symbol: existing.Symbol);
                            continue;
                        }
                    }

                    AddOrReplace(new MemberCandidate(
                        name: prop.Name,
                        type: prop.Type,
                        isOptional: isOptional,
                        isKey: isKey,
                        isSettable: isSettable,
                        isRequired: prop.IsRequired,
                        location: prop.Locations.FirstOrDefault() ?? Location.None,
                        symbol: prop));
                }
                else if (includeFields && member is IFieldSymbol field)
                {
                    if (field.IsStatic || field.IsConst || field.IsImplicitlyDeclared)
                    {
                        continue;
                    }

                    if (field.DeclaredAccessibility is not (Accessibility.Public or Accessibility.Internal))
                    {
                        continue;
                    }

                    bool isKey = TypeClassification.HasAttribute(field, MetadataNames.FactKeyAttribute);
                    bool isOptional = field.NullableAnnotation == NullableAnnotation.Annotated;

                    AddOrReplace(new MemberCandidate(
                        name: field.Name,
                        type: field.Type,
                        isOptional: isOptional,
                        isKey: isKey,
                        isSettable: !field.IsReadOnly,
                        isRequired: field.IsRequired,
                        location: field.Locations.FirstOrDefault() ?? Location.None,
                        symbol: field));
                }
            }
        }

        return result;
    }
}
