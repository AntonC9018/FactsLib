using System.Collections.Immutable;
using Microsoft.CodeAnalysis;
using SourceGeneration.Helpers;

namespace FactsLib.Shared;

public readonly record struct FactKindAnalysisResult(
    FactKindModel? Model,
    ImmutableArray<Diagnostic> Diagnostics);

public readonly record struct ObjectBuildResult(
    ObjectModel? Model,
    bool HasError);

/// <summary>A property or field of an object that is saved.</summary>
public readonly record struct SavedMember(ITypeSymbol Type, bool IsOptional, bool IsKey);

public static class FactTypeReader
{
    private const int MaxNestingDepth = 32;

    private static Location GetLocation(ISymbol symbol)
    {
        return symbol.Locations.FirstOrDefault() ?? Location.None;
    }

    public static FactKindAnalysisResult AnalyzeFactKind(
        INamedTypeSymbol type,
        Compilation compilation)
    {
        var diagnostics = ImmutableArray.CreateBuilder<Diagnostic>();

        bool isInvalid = false;
        Location typeLocation = GetLocation(type);
        void AddInvalidFactKind(string reason)
        {
            diagnostics.Add(Diagnostic.Create(
                FactsDiagnostics.InvalidFactKind,
                typeLocation,
                type.Name,
                reason));
        }

        if (TypeClassification.HasTypeParameters(type))
        {
            AddInvalidFactKind("generic types and types nested inside generic types are not supported");
            isInvalid = true;
        }

        if (type.IsAbstract || type.IsStatic || type.TypeKind is not (TypeKind.Class or TypeKind.Struct))
        {
            AddInvalidFactKind("type must be a non-abstract class or struct");
            isInvalid = true;
        }

        if (type.IsRefLikeType)
        {
            AddInvalidFactKind("ref struct types are not supported");
            isInvalid = true;
        }

        if (!TypeClassification.IsAccessible(type))
        {
            AddInvalidFactKind("type and all containing types must be public or internal");
            isInvalid = true;
        }

        if (type.Name == "NewKey")
        {
            AddInvalidFactKind("a fact kind cannot be named 'NewKey' because it collides with the generated NewKey extension");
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
            compilation: compilation,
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
            .OrderBy(static n => n.GlobalTypeName, StringComparer.Ordinal)
            .ToImmutableArray();

        var model = new FactKindModel(
            build.Model,
            keys.AsEquatableArray(),
            orderedNested.AsEquatableArray());
        return new FactKindAnalysisResult(model, diagnostics.ToImmutable());
    }

    public static PartitionKeyModel? AnalyzePartitionKey(ITypeSymbol type, Compilation compilation)
    {
        ITypeSymbol underlying = TypeClassification.UnwrapNullableType(type).Underlying;
        if (underlying.IsRefLikeType || !TypeClassification.IsAccessible(underlying))
        {
            return null;
        }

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
                ShortName: shortName,
                GlobalTypeName: globalTypeName,
                Leaves: ImmutableArray.Create(leaf).AsEquatableArray());
        }

        if (underlying is not INamedTypeSymbol named || !TypeClassification.IsNestedCompositeCandidate(named))
        {
            return null;
        }

        if (ReadLeaves(named, compilation) is not { } leaves)
        {
            return null;
        }

        if (leaves.Any(static l => l.IsOptional || l.GlobalTypeName == "global::FactsLib.FileContent"))
        {
            return null;
        }

        ImmutableArray<LeafPropertyModel> keyLeaves = leaves
            .Select(static l => l with
            {
                IsKey = true,
            })
            .ToImmutableArray();

        return new PartitionKeyModel(
            ShortName: shortName,
            GlobalTypeName: globalTypeName,
            Leaves: keyLeaves.AsEquatableArray());
    }

    /// <summary>Reads the properties of an object, such as a key. Returns null if it is invalid or has none.</summary>
    public static ImmutableArray<LeafPropertyModel>? ReadLeaves(INamedTypeSymbol type, Compilation compilation)
    {
        var ancestors = new HashSet<INamedTypeSymbol>(SymbolEqualityComparer.Default)
        {
            type,
        };
        ObjectBuildResult build = BuildObjectModel(
            type,
            isFactKind: false,
            compilation: compilation,
            ancestors,
            nestedTypes: new Dictionary<string, ObjectModel>(StringComparer.Ordinal),
            diagnostics: ImmutableArray.CreateBuilder<Diagnostic>(),
            out _);
        if (build.HasError || build.Model is null || build.Model.Leaves.Length == 0)
        {
            return null;
        }

        return build.Model.Leaves.AsImmutableArray();
    }

    /// <summary>Reads the type of a rule's inputs, or returns null if no code can be generated for it.</summary>
    public static InputsModel? AnalyzeInputs(ITypeSymbol type, Compilation compilation)
    {
        if (type is not INamedTypeSymbol named || !TypeClassification.IsNestedCompositeCandidate(named))
        {
            return null;
        }

        var members = ImmutableArray.CreateBuilder<InputMemberModel>();
        foreach (MemberCandidate member in GetSavedMembers(named))
        {
            // The others are not supported. The library reports them when the engine opens.
            if (ReadInput(member) is { } input)
            {
                members.Add(input);
            }
        }

        if (members.Count == 0)
        {
            return null;
        }

        string globalTypeName = TypeClassification.GetGlobalTypeName(named);
        string ns = TypeClassification.GetNamespace(named);
        AccessorExtension extension = FindExtension(
            named,
            $"global::FactsLib.Inputs<{globalTypeName}>",
            compilation);
        return new InputsModel(
            GlobalTypeName: globalTypeName,
            Namespace: ns,
            Extension: extension,
            Members: members.ToImmutable().AsEquatableArray());
    }

    private static InputMemberModel? ReadInput(MemberCandidate member)
    {
        UnwrappedType fact = TypeClassification.UnwrapNullableType(member.Type);
        InputCount? count = fact.IsOptional ? InputCount.Optional : InputCount.One;
        if (TypeClassification.IsFactCollection(member.Type))
        {
            ITypeSymbol item = ((INamedTypeSymbol) member.Type).TypeArguments[0];
            fact = TypeClassification.UnwrapNullableType(item);
            count = InputCount.Set;
        }
        else if (!fact.IsValueType && member.Type.NullableAnnotation == NullableAnnotation.None)
        {
            count = null;
        }

        if (!TypeClassification.IsNestedCompositeCandidate(fact.Underlying))
        {
            return null;
        }

        string factTypeName = TypeClassification.GetGlobalTypeName(fact.Underlying);
        bool isPublic = member.IsPublic && TypeClassification.IsEffectivelyPublic(fact.Underlying);
        return new InputMemberModel(
            Name: member.Name,
            GlobalTypeName: factTypeName,
            IsPublic: isPublic,
            Count: count);
    }

    /// <summary>Reads the type of a rule's outputs, or returns null unless each of its members is facts.</summary>
    public static OutputsModel? AnalyzeOutputs(ITypeSymbol type, Compilation compilation)
    {
        if (type is not INamedTypeSymbol named || !TypeClassification.IsNestedCompositeCandidate(named))
        {
            return null;
        }

        if (TypeClassification.HasAttribute(named, MetadataNames.FactKindAttribute))
        {
            return null;
        }

        var members = ImmutableArray.CreateBuilder<OutputMemberModel>();
        foreach (MemberCandidate member in GetSavedMembers(named))
        {
            if (ReadOutput(member) is not { } output)
            {
                return null;
            }

            members.Add(output);
        }

        if (members.Count == 0)
        {
            return null;
        }

        string shortName = TypeClassification.SanitizeIdentifier(named.Name);
        string globalTypeName = TypeClassification.GetGlobalTypeName(named);
        return new OutputsModel(
            ShortName: shortName,
            GlobalTypeName: globalTypeName,
            IsReferenceType: named.IsReferenceType,
            Members: members.ToImmutable().AsEquatableArray());
    }

    /// <summary>Returns null unless the member is a fact, a nullable fact or an array of facts.</summary>
    private static OutputMemberModel? ReadOutput(MemberCandidate member)
    {
        UnwrappedType fact = TypeClassification.UnwrapNullableType(member.Type);
        OutputCount count = fact.IsOptional ? OutputCount.Optional : OutputCount.One;
        if (member.Type is IArrayTypeSymbol { IsSZArray: true } array)
        {
            bool isArrayOptional = fact.IsOptional;
            fact = TypeClassification.UnwrapNullableType(array.ElementType);
            if (isArrayOptional || fact.IsOptional)
            {
                return null;
            }

            count = OutputCount.Many;
        }

        if (!TypeClassification.IsNestedCompositeCandidate(fact.Underlying))
        {
            return null;
        }

        string factTypeName = TypeClassification.GetGlobalTypeName(fact.Underlying);
        return new OutputMemberModel(Name: member.Name, GlobalTypeName: factTypeName, Count: count);
    }

    /// <summary>Finds a member of an object. Returns null if it is not saved, such as one computed from others.</summary>
    /// <param name="type">The type of the object, which may inherit the member.</param>
    /// <param name="member">The member.</param>
    public static SavedMember? FindSavedMember(ITypeSymbol type, ISymbol member)
    {
        if (GetMemberType(member) is not { } memberType)
        {
            return null;
        }

        // Only the type that it stands for says what is saved.
        if (type is ITypeParameterSymbol)
        {
            bool isOptional = TypeClassification.UnwrapNullableType(memberType).IsOptional;
            return new SavedMember(memberType, IsOptional: isOptional, IsKey: false);
        }

        if (type is not INamedTypeSymbol named || !TypeClassification.IsObject(named))
        {
            return null;
        }

        List<MemberCandidate> members = GetSavedMembers(named);
        MemberCandidate? saved = members.Find(candidate => candidate.Name == member.Name);
        if (saved is null)
        {
            return null;
        }

        bool mayBeNull = saved.IsOptional || TypeClassification.UnwrapNullableType(saved.Type).IsOptional;
        return new SavedMember(saved.Type, IsOptional: mayBeNull, IsKey: saved.IsKey);
    }

    /// <summary>Returns the declared type of a property or field, or null for another member.</summary>
    public static ITypeSymbol? GetMemberType(ISymbol member)
    {
        return member switch
        {
            IPropertySymbol property => property.Type,
            IFieldSymbol field => field.Type,
            _ => null,
        };
    }

    /// <summary>Returns the members that the constructor or an initializer sets, so not the computed ones.</summary>
    private static List<MemberCandidate> GetSavedMembers(INamedTypeSymbol type)
    {
        SelectBestConstructor(type, out List<MemberCandidate> members, out _, out _);
        return members;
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
            bool isFromCtor,
            bool isPublic,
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
            IsPublic = isPublic;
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
        public bool IsPublic { get; }
        public Location Location { get; }
        public ISymbol Symbol { get; }
    }

    private static ObjectBuildResult BuildObjectModel(
        INamedTypeSymbol type,
        bool isFactKind,
        Compilation compilation,
        HashSet<INamedTypeSymbol> ancestors,
        Dictionary<string, ObjectModel> nestedTypes,
        ImmutableArray<Diagnostic>.Builder diagnostics,
        out ImmutableArray<KeyMemberModel> keyMembers)
    {
        bool hasError = false;
        var keyBuilder = ImmutableArray.CreateBuilder<KeyMemberModel>();
        void AddNoAccessibleConstructor()
        {
            diagnostics.Add(Diagnostic.Create(
                FactsDiagnostics.NoAccessibleConstructor,
                GetLocation(type),
                type.Name));
        }

        void AddFactKeyDiagnostic(
            DiagnosticDescriptor descriptor,
            Location location,
            string propertyName)
        {
            diagnostics.Add(Diagnostic.Create(descriptor, location, propertyName, type.Name));
        }

        void AddUnsupportedProperty(MemberCandidate member)
        {
            string shortTypeName = TypeClassification.GetShortTypeName(member.Type);
            diagnostics.Add(Diagnostic.Create(
                FactsDiagnostics.UnsupportedPropertyType,
                member.Location,
                member.Name,
                type.Name,
                shortTypeName));
        }

        IMethodSymbol? chosenCtor = SelectBestConstructor(
            type,
            out List<MemberCandidate> collected,
            out List<string> ctorArgNames,
            out bool useObjectInitializer);

        IMethodSymbol? parameterlessCtor = null;
        if (useObjectInitializer && !TryGetAccessibleParameterlessConstructor(type, out parameterlessCtor))
        {
            AddNoAccessibleConstructor();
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

        foreach (MemberCandidate member in collected)
        {
            if (member.Name == "Accessor")
            {
                diagnostics.Add(Diagnostic.Create(
                    FactsDiagnostics.InvalidFactKind,
                    member.Location,
                    type.Name,
                    "a property cannot be named 'Accessor' because it collides with the generated Accessor extension"));
                hasError = true;
                continue;
            }

            UnwrappedType unwrapped = TypeClassification.UnwrapNullableType(member.Type);
            bool isOptional = member.IsOptional || unwrapped.IsOptional;
            string memberGlobalType = TypeClassification.GetGlobalTypeName(unwrapped.Underlying);
            bool memberIsPublic = member.IsPublic && TypeClassification.IsEffectivelyPublic(unwrapped.Underlying);
            int leafStart = leafModels.Count;

            void RegisterMember(bool isInPlace, bool isNested, int leafCount)
            {
                memberModels.Add(new MemberModel(
                    Name: member.Name,
                    GlobalTypeName: memberGlobalType,
                    IsOptional: isOptional,
                    IsInPlace: isInPlace,
                    IsNested: isNested,
                    IsKey: member.IsKey,
                    IsPublic: memberIsPublic,
                    LeafStartIndex: leafStart,
                    LeafCount: leafCount));
                memberByName[member.Name] = new MemberFlags(
                    IsInPlace: isInPlace,
                    IsOptional: isOptional,
                    LeafStartIndex: leafStart);
            }

            void RegisterKeyMember(bool isInPlace, bool isNested, EquatableArray<LeafPropertyModel> leaves)
            {
                string paramName = AllocateUniqueParameterName(member.Name, usedKeyParamNames);
                keyBuilder.Add(new KeyMemberModel(
                    MemberName: member.Name,
                    ParamName: paramName,
                    GlobalTypeName: memberGlobalType,
                    IsInPlace: isInPlace,
                    IsNested: isNested,
                    IsPublic: memberIsPublic,
                    Leaves: leaves));
            }

            if (isFactKind && member.IsKey)
            {
                if (isOptional)
                {
                    AddFactKeyDiagnostic(FactsDiagnostics.OptionalFactKey, member.Location, member.Name);
                    hasError = true;
                }

                if (TypeClassification.IsFileContent(unwrapped.Underlying))
                {
                    AddFactKeyDiagnostic(FactsDiagnostics.FileContentFactKey, member.Location, member.Name);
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

                RegisterMember(isInPlace: isInPlace, isNested: false, leafCount: 1);

                if (isFactKind && member.IsKey)
                {
                    EquatableArray<LeafPropertyModel> singleLeaf = ImmutableArray
                        .Create(leaf)
                        .AsEquatableArray();
                    RegisterKeyMember(isInPlace: isInPlace, isNested: false, leaves: singleLeaf);
                }
            }
            else if (unwrapped.Underlying is INamedTypeSymbol nestedSymbol
                && TypeClassification.IsNestedCompositeCandidate(nestedSymbol))
            {
                if (ancestors.Count >= MaxNestingDepth || !ancestors.Add(nestedSymbol))
                {
                    AddUnsupportedProperty(member);
                    hasError = true;
                    continue;
                }

                ObjectBuildResult nestedBuild = BuildObjectModel(
                    nestedSymbol,
                    isFactKind: false,
                    compilation: compilation,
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
                    AddUnsupportedProperty(member);
                    hasError = true;
                    continue;
                }

                nestedTypes[nestedModel.GlobalTypeName] = nestedModel;

                var keyLeaves = ImmutableArray.CreateBuilder<LeafPropertyModel>();
                foreach (LeafPropertyModel nestedLeaf in nestedModel.Leaves)
                {
                    bool leafOptional = isOptional || nestedLeaf.IsOptional;
                    if (isFactKind && member.IsKey)
                    {
                        if (nestedLeaf.IsOptional)
                        {
                            string nestedLeafName = $"{member.Name}.{nestedLeaf.FlatName}";
                            AddFactKeyDiagnostic(
                                FactsDiagnostics.OptionalFactKey,
                                member.Location,
                                nestedLeafName);
                            hasError = true;
                        }

                        if (nestedLeaf.GlobalTypeName == "global::FactsLib.FileContent")
                        {
                            string nestedLeafName = $"{member.Name}.{nestedLeaf.FlatName}";
                            AddFactKeyDiagnostic(
                                FactsDiagnostics.FileContentFactKey,
                                member.Location,
                                nestedLeafName);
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

                RegisterMember(isInPlace: true, isNested: true, leafCount: nestedModel.Leaves.Length);

                if (isFactKind && member.IsKey)
                {
                    RegisterKeyMember(
                        isInPlace: true,
                        isNested: true,
                        leaves: keyLeaves.ToImmutable().AsEquatableArray());
                }
            }
            else
            {
                AddUnsupportedProperty(member);
                hasError = true;
            }
        }

        var initializedSymbols = new HashSet<ISymbol>(SymbolEqualityComparer.Default);
        bool hasCtor = !useObjectInitializer && chosenCtor is not null;
        if (hasCtor)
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
        }

        foreach (MemberCandidate member in collected)
        {
            if (!member.IsSettable)
            {
                continue;
            }

            bool keepInCtorOnly = setsRequiredMembers || !member.IsRequired;
            if (hasCtor && member.IsFromCtor && keepInCtorOnly)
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

        if (!hasError && !setsRequiredMembers)
        {
            if (HasMissingRequiredMember(type, initializedSymbols))
            {
                AddNoAccessibleConstructor();
                hasError = true;
            }
        }

        keyMembers = keyBuilder.ToImmutable();

        if (hasError)
        {
            return new ObjectBuildResult(null, HasError: true);
        }

        string shortName = TypeClassification.SanitizeIdentifier(type.Name);
        string globalTypeName = TypeClassification.GetGlobalTypeName(type);
        string ns = TypeClassification.GetNamespace(type);
        AccessorExtension extension = FindExtension(type, globalTypeName, compilation);

        var result = new ObjectModel(
            ShortName: shortName,
            GlobalTypeName: globalTypeName,
            Namespace: ns,
            Extension: extension,
            UseObjectInitializer: useObjectInitializer,
            CtorArgs: ctorArgs.ToImmutable().AsEquatableArray(),
            InitMembers: initMembers.ToImmutable().AsEquatableArray(),
            Members: memberModels.ToImmutable().AsEquatableArray(),
            Leaves: leafModels.ToImmutable().AsEquatableArray());

        return new ObjectBuildResult(result, HasError: false);
    }

    /// <summary>
    /// Both the project of a type and one that uses it can generate its properties. The user's code
    /// compiles only if it sees one of them.
    /// </summary>
    /// <param name="type">Its project owns the properties.</param>
    /// <param name="extendedTypeName">What the properties extend, which names the class.</param>
    /// <param name="compilation">The project to generate code for.</param>
    private static AccessorExtension FindExtension(
        INamedTypeSymbol type,
        string extendedTypeName,
        Compilation compilation)
    {
        if (SymbolEqualityComparer.Default.Equals(type.ContainingAssembly, compilation.Assembly))
        {
            return new AccessorExtension(
                OwnerKey: extendedTypeName,
                IsPublic: TypeClassification.IsEffectivelyPublic(type),
                IsInReference: false);
        }

        string className = AccessorExtension.BuildClassName(extendedTypeName);
        string ns = TypeClassification.GetNamespace(type);
        string metadataName = ns.Length == 0 ? className : $"{ns}.{className}";
        bool isInReference = compilation
            .GetTypesByMetadataName(metadataName)
            .Any(found => compilation.IsSymbolAccessibleWithin(symbol: found, within: compilation.Assembly));
        return new AccessorExtension(
            OwnerKey: $"{extendedTypeName}@{compilation.AssemblyName}",
            IsPublic: false,
            IsInReference: isInReference);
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
        out List<MemberCandidate> collected,
        out List<string> ctorArgNames,
        out bool useObjectInitializer)
    {
        List<MemberCandidate> properties = GetReadableCandidateProperties(type);

        var ctorKeyMembers = new HashSet<ISymbol>(SymbolEqualityComparer.Default);
        IMethodSymbol? bestCtor = null;
        int bestMatchCount = -1;

        foreach (IMethodSymbol ctor in type.InstanceConstructors)
        {
            if (ctor.Parameters.Length == 0
                || !TypeClassification.IsAccessible(ctor.DeclaredAccessibility))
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

        collected = new List<MemberCandidate>();
        ctorArgNames = new List<string>();
        var seen = new HashSet<string>(StringComparer.Ordinal);
        useObjectInitializer = bestCtor is null;

        if (bestCtor is not null)
        {
            foreach (IParameterSymbol param in bestCtor.Parameters)
            {
                MemberCandidate matched = FindMatchingMember(param, properties)!;
                ctorArgNames.Add(matched.Name);
                if (!seen.Add(matched.Name))
                {
                    continue;
                }

                bool isKey = IsKeyParameter(matched, param, ctorKeyMembers);
                bool isOptional = matched.IsOptional || param.NullableAnnotation == NullableAnnotation.Annotated;
                Location location = param.Locations.FirstOrDefault() ?? matched.Location;
                collected.Add(new MemberCandidate(
                    name: matched.Name,
                    type: matched.Type,
                    isOptional: isOptional,
                    isKey: isKey,
                    isSettable: matched.IsSettable,
                    isRequired: matched.IsRequired,
                    isFromCtor: true,
                    isPublic: matched.IsPublic,
                    location: location,
                    symbol: matched.Symbol));
            }
        }

        foreach (MemberCandidate candidate in properties)
        {
            if (!candidate.IsSettable || seen.Contains(candidate.Name))
            {
                continue;
            }

            seen.Add(candidate.Name);
            bool isKey = candidate.IsKey || ctorKeyMembers.Contains(candidate.Symbol);
            collected.Add(new MemberCandidate(
                name: candidate.Name,
                type: candidate.Type,
                isOptional: candidate.IsOptional,
                isKey: isKey,
                isSettable: candidate.IsSettable,
                isRequired: candidate.IsRequired,
                isFromCtor: false,
                isPublic: candidate.IsPublic,
                location: candidate.Location,
                symbol: candidate.Symbol));
        }

        return bestCtor;
    }

    private static bool IsKeyParameter(
        MemberCandidate matched,
        IParameterSymbol param,
        HashSet<ISymbol> ctorKeyMembers)
    {
        if (matched.IsKey)
        {
            return true;
        }

        if (ctorKeyMembers.Contains(matched.Symbol))
        {
            return true;
        }

        if (TypeClassification.HasAttribute(param, MetadataNames.FactKeyAttribute))
        {
            return true;
        }

        return false;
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

    private static List<MemberCandidate> GetReadableCandidateProperties(INamedTypeSymbol type)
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

                    bool isPublic = prop.GetMethod.DeclaredAccessibility == Accessibility.Public;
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
                                type: prop.Type,
                                isOptional: isOptional,
                                isKey: existing.IsKey || isKey,
                                isSettable: existing.IsSettable || isSettable,
                                isRequired: existing.IsRequired || prop.IsRequired,
                                isFromCtor: false,
                                isPublic: isPublic,
                                location: location,
                                symbol: existing.Symbol);
                            continue;
                        }
                    }

                    var propCandidate = new MemberCandidate(
                        name: prop.Name,
                        type: prop.Type,
                        isOptional: isOptional,
                        isKey: isKey,
                        isSettable: isSettable,
                        isRequired: prop.IsRequired,
                        isFromCtor: false,
                        isPublic: isPublic,
                        location: GetLocation(prop),
                        symbol: prop);
                    AddOrReplace(propCandidate);
                }
                else if (member is IFieldSymbol field)
                {
                    if (field.IsStatic || field.IsConst || field.IsImplicitlyDeclared)
                    {
                        continue;
                    }

                    if (field.DeclaredAccessibility is not (Accessibility.Public or Accessibility.Internal))
                    {
                        continue;
                    }

                    bool isPublic = field.DeclaredAccessibility == Accessibility.Public;
                    bool isKey = TypeClassification.HasAttribute(field, MetadataNames.FactKeyAttribute);
                    bool isOptional = field.NullableAnnotation == NullableAnnotation.Annotated;

                    var fieldCandidate = new MemberCandidate(
                        name: field.Name,
                        type: field.Type,
                        isOptional: isOptional,
                        isKey: isKey,
                        isSettable: !field.IsReadOnly,
                        isRequired: field.IsRequired,
                        isFromCtor: false,
                        isPublic: isPublic,
                        location: GetLocation(field),
                        symbol: field);
                    AddOrReplace(fieldCandidate);
                }
            }
        }

        return result;
    }
}
