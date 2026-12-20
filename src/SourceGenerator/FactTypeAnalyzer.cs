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
    public static FactKindAnalysisResult AnalyzeFactKind(INamedTypeSymbol type)
    {
        var diagnostics = ImmutableArray.CreateBuilder<Diagnostic>();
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
        if (keys.Length == 0)
        {
            Location location = type.Locations.FirstOrDefault() ?? Location.None;
            diagnostics.Add(Diagnostic.Create(
                FactsDiagnostics.MissingFactKey,
                location,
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
            bool isFromCtor,
            Location location)
        {
            Name = name;
            Type = type;
            IsOptional = isOptional;
            IsKey = isKey;
            IsSettable = isSettable;
            IsFromCtor = isFromCtor;
            Location = location;
        }

        public string Name { get; }
        public ITypeSymbol Type { get; }
        public bool IsOptional { get; }
        public bool IsKey { get; }
        public bool IsSettable { get; }
        public bool IsFromCtor { get; }
        public Location Location { get; }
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
            bool isBacked,
            Location location)
        {
            Name = name;
            Type = type;
            IsOptional = isOptional;
            IsKey = isKey;
            IsSettable = isSettable;
            IsBacked = isBacked;
            Location = location;
        }

        public string Name { get; }
        public ITypeSymbol Type { get; }
        public bool IsOptional { get; }
        public bool IsKey { get; }
        public bool IsSettable { get; }
        public bool IsBacked { get; }
        public Location Location { get; }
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
            out bool useObjectInitializer);

        var memberModels = ImmutableArray.CreateBuilder<MemberModel>();
        var leafModels = ImmutableArray.CreateBuilder<LeafPropertyModel>();
        var ctorArgs = ImmutableArray.CreateBuilder<CtorArgModel>();
        var initMembers = ImmutableArray.CreateBuilder<CtorArgModel>();
        var memberByName = new Dictionary<string, MemberFlags>(StringComparer.OrdinalIgnoreCase);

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
            if (leafKind != LeafKind.None)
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
                    string paramName = TypeClassification.ToParameterName(member.Name);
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
                bool added = ancestors.Add(nestedSymbol);
                if (!added)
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
                    string paramName = TypeClassification.ToParameterName(member.Name);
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

        if (!useObjectInitializer && chosenCtor is not null)
        {
            foreach (IParameterSymbol param in chosenCtor.Parameters)
            {
                CollectedMember? matched = collected.FirstOrDefault(
                    m => string.Equals(m.Name, param.Name, StringComparison.OrdinalIgnoreCase));
                if (matched is not null && memberByName.TryGetValue(matched.Name, out MemberFlags info))
                {
                    ctorArgs.Add(new CtorArgModel(
                        MemberName: matched.Name,
                        IsInPlace: info.IsInPlace,
                        IsOptional: info.IsOptional,
                        LeafStartIndex: info.LeafStartIndex));
                }
            }

            foreach (CollectedMember member in collected)
            {
                if (member.IsFromCtor || !member.IsSettable)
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
                }
            }
        }
        else
        {
            foreach (CollectedMember member in collected)
            {
                if (memberByName.TryGetValue(member.Name, out MemberFlags info))
                {
                    initMembers.Add(new CtorArgModel(
                        MemberName: member.Name,
                        IsInPlace: info.IsInPlace,
                        IsOptional: info.IsOptional,
                        LeafStartIndex: info.LeafStartIndex));
                }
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

    private static IMethodSymbol? SelectBestConstructor(
        INamedTypeSymbol type,
        out List<CollectedMember> collected,
        out bool useObjectInitializer)
    {
        List<MemberCandidate> properties = GetReadableCandidateProperties(type, includeFields: true);

        IMethodSymbol? bestCtor = null;
        int bestMatchCount = -1;

        foreach (IMethodSymbol ctor in type.InstanceConstructors)
        {
            if (ctor.IsImplicitlyDeclared && ctor.Parameters.Length == 0)
            {
                continue;
            }

            if (ctor.DeclaredAccessibility is not (Accessibility.Public or Accessibility.Internal))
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
                bool found = properties.Any(
                    p => string.Equals(p.Name, param.Name, StringComparison.OrdinalIgnoreCase));
                if (!found)
                {
                    allMatch = false;
                    break;
                }
            }

            if (allMatch && ctor.Parameters.Length > bestMatchCount)
            {
                bestMatchCount = ctor.Parameters.Length;
                bestCtor = ctor;
            }
        }

        collected = new List<CollectedMember>();
        var seen = new HashSet<string>(StringComparer.Ordinal);

        if (bestCtor is not null)
        {
            useObjectInitializer = false;
            foreach (IParameterSymbol param in bestCtor.Parameters)
            {
                MemberCandidate matched = properties.First(
                    p => string.Equals(p.Name, param.Name, StringComparison.OrdinalIgnoreCase));
                seen.Add(matched.Name);
                bool isKey = matched.IsKey || TypeClassification.HasAttribute(param, MetadataNames.FactKeyAttribute);
                bool isOptional = matched.IsOptional || param.NullableAnnotation == NullableAnnotation.Annotated;
                Location location = param.Locations.FirstOrDefault() ?? matched.Location;
                collected.Add(new CollectedMember(
                    name: matched.Name,
                    type: matched.Type,
                    isOptional: isOptional,
                    isKey: isKey,
                    isSettable: matched.IsSettable,
                    isFromCtor: true,
                    location: location));
            }

            foreach (MemberCandidate candidate in properties)
            {
                if (seen.Contains(candidate.Name) || !candidate.IsSettable)
                {
                    continue;
                }

                seen.Add(candidate.Name);
                collected.Add(new CollectedMember(
                    name: candidate.Name,
                    type: candidate.Type,
                    isOptional: candidate.IsOptional,
                    isKey: candidate.IsKey,
                    isSettable: candidate.IsSettable,
                    isFromCtor: false,
                    location: candidate.Location));
            }
        }
        else
        {
            useObjectInitializer = true;
            foreach (MemberCandidate candidate in properties)
            {
                if (!candidate.IsBacked)
                {
                    continue;
                }

                seen.Add(candidate.Name);
                collected.Add(new CollectedMember(
                    name: candidate.Name,
                    type: candidate.Type,
                    isOptional: candidate.IsOptional,
                    isKey: candidate.IsKey,
                    isSettable: candidate.IsSettable,
                    isFromCtor: false,
                    location: candidate.Location));
            }
        }

        return bestCtor;
    }

    private static List<MemberCandidate> GetReadableCandidateProperties(INamedTypeSymbol type, bool includeFields)
    {
        var result = new List<MemberCandidate>();
        var seenNames = new HashSet<string>(StringComparer.Ordinal);
        var backingFieldNames = new HashSet<string>(StringComparer.Ordinal);

        // Walk hierarchy from base to derived so base members precede derived members.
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
            backingFieldNames.Clear();

            foreach (ISymbol member in current.GetMembers())
            {
                if (member is not IFieldSymbol field || !field.IsImplicitlyDeclared)
                {
                    continue;
                }

                bool isBackingField = field.Name.StartsWith("<", StringComparison.Ordinal)
                    && field.Name.EndsWith(">k__BackingField", StringComparison.Ordinal);
                if (!isBackingField)
                {
                    continue;
                }

                int end = field.Name.IndexOf('>');
                if (end > 1)
                {
                    backingFieldNames.Add(field.Name.Substring(startIndex: 1, length: end - 1));
                }
            }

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

                    if (!seenNames.Add(prop.Name))
                    {
                        continue;
                    }

                    bool isSettable = prop.SetMethod is { DeclaredAccessibility: Accessibility.Public or Accessibility.Internal };
                    bool isBacked = isSettable || backingFieldNames.Contains(prop.Name);
                    bool isKey = TypeClassification.HasAttribute(prop, MetadataNames.FactKeyAttribute);
                    bool isOptional = prop.NullableAnnotation == NullableAnnotation.Annotated;

                    result.Add(new MemberCandidate(
                        name: prop.Name,
                        type: prop.Type,
                        isOptional: isOptional,
                        isKey: isKey,
                        isSettable: isSettable,
                        isBacked: isBacked,
                        location: prop.Locations.FirstOrDefault() ?? Location.None));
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

                    if (!seenNames.Add(field.Name))
                    {
                        continue;
                    }

                    bool isKey = TypeClassification.HasAttribute(field, MetadataNames.FactKeyAttribute);
                    bool isOptional = field.NullableAnnotation == NullableAnnotation.Annotated;

                    result.Add(new MemberCandidate(
                        name: field.Name,
                        type: field.Type,
                        isOptional: isOptional,
                        isKey: isKey,
                        isSettable: !field.IsReadOnly,
                        isBacked: true,
                        location: field.Locations.FirstOrDefault() ?? Location.None));
                }
            }
        }

        return result;
    }
}
