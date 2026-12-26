using System.Text;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using SourceGeneration.Extensions;

namespace FactsLib.Shared;

public enum LeafKind
{
    None,
    Value,
    InPlace,
}

public readonly record struct UnwrappedType(
    ITypeSymbol Underlying,
    bool IsOptional,
    bool IsValueType);

public static class TypeClassification
{
    private static readonly SymbolDisplayFormat GlobalNonNullableFormat = new(
        globalNamespaceStyle: SymbolDisplayGlobalNamespaceStyle.Included,
        typeQualificationStyle: SymbolDisplayTypeQualificationStyle.NameAndContainingTypesAndNamespaces,
        genericsOptions: SymbolDisplayGenericsOptions.IncludeTypeParameters,
        miscellaneousOptions:
            SymbolDisplayMiscellaneousOptions.EscapeKeywordIdentifiers
            | SymbolDisplayMiscellaneousOptions.UseSpecialTypes);

    private static readonly SymbolDisplayFormat ShortDisplayFormat = new(
        typeQualificationStyle: SymbolDisplayTypeQualificationStyle.NameOnly,
        genericsOptions: SymbolDisplayGenericsOptions.IncludeTypeParameters,
        miscellaneousOptions:
            SymbolDisplayMiscellaneousOptions.UseSpecialTypes
            | SymbolDisplayMiscellaneousOptions.IncludeNullableReferenceTypeModifier);

    private static readonly SymbolDisplayFormat NamespaceFormat = new(
        typeQualificationStyle: SymbolDisplayTypeQualificationStyle.NameAndContainingTypesAndNamespaces,
        miscellaneousOptions: SymbolDisplayMiscellaneousOptions.EscapeKeywordIdentifiers);

    public static string GetGlobalTypeName(ITypeSymbol type)
    {
        ITypeSymbol nonNull = UnwrapNullableType(type).Underlying;
        return nonNull.ToDisplayString(GlobalNonNullableFormat);
    }

    public static string GetShortTypeName(ITypeSymbol type)
    {
        return type.ToDisplayString(ShortDisplayFormat);
    }

    public static UnwrappedType UnwrapNullableType(ITypeSymbol type)
    {
        if (type is INamedTypeSymbol
            {
                OriginalDefinition.SpecialType: SpecialType.System_Nullable_T,
                TypeArguments.Length: 1,
            } nullable)
        {
            ITypeSymbol inner = nullable.TypeArguments[0];
            return new UnwrappedType(
                inner.WithNullableAnnotation(NullableAnnotation.NotAnnotated),
                IsOptional: true,
                IsValueType: true);
        }

        bool isOptional = type.NullableAnnotation == NullableAnnotation.Annotated;
        ITypeSymbol unwrapped = type;
        if (isOptional)
        {
            unwrapped = type.WithNullableAnnotation(NullableAnnotation.NotAnnotated);
        }

        return new UnwrappedType(
            Underlying: unwrapped,
            IsOptional: isOptional,
            IsValueType: unwrapped.IsValueType);
    }

    public static LeafKind GetLeafKind(ITypeSymbol underlyingType)
    {
        if (underlyingType.IsRefLikeType)
        {
            return LeafKind.None;
        }

        switch (underlyingType.SpecialType)
        {
            case SpecialType.System_Int32:
            case SpecialType.System_Int64:
            case SpecialType.System_Boolean:
                return LeafKind.Value;
            case SpecialType.System_String:
                return LeafKind.InPlace;
        }

        if (underlyingType.TypeKind == TypeKind.Enum)
        {
            return LeafKind.Value;
        }

        if (IsByteArray(underlyingType))
        {
            return LeafKind.InPlace;
        }

        if (underlyingType is not INamedTypeSymbol named)
        {
            return LeafKind.None;
        }

        string metadataName = GetFullMetadataName(named.OriginalDefinition);
        if (metadataName is
            MetadataNames.DateTimeOffset
            or MetadataNames.DateOnly
            or MetadataNames.Guid)
        {
            return LeafKind.Value;
        }

        if (metadataName == MetadataNames.FileContent)
        {
            return LeafKind.InPlace;
        }

        bool isHashOrFingerprint = metadataName is MetadataNames.HashGeneric or MetadataNames.FingerprintGeneric;
        if (isHashOrFingerprint && named.TypeArguments.Length == 1)
        {
            ITypeSymbol arg = named.TypeArguments[0];
            if (arg.SpecialType == SpecialType.System_String || IsByteArray(arg))
            {
                return LeafKind.Value;
            }
        }

        return LeafKind.None;
    }

    public static bool IsFileContent(ITypeSymbol underlyingType)
    {
        return underlyingType is INamedTypeSymbol named
            && GetFullMetadataName(named) == MetadataNames.FileContent;
    }

    /// <summary>Whether the type is an object of properties for which code can be generated.</summary>
    public static bool IsNestedCompositeCandidate(ITypeSymbol underlyingType)
    {
        if (underlyingType is not INamedTypeSymbol named)
        {
            return false;
        }

        if (!IsAccessible(named) || IsOpenGeneric(named))
        {
            return false;
        }

        bool isObject = IsObject(named);
        return isObject;
    }

    /// <summary>
    /// Whether the type is an object of properties, such as a fact or a key. The library can read those that generated
    /// code cannot name too, such as private ones.
    /// </summary>
    public static bool IsObject(INamedTypeSymbol named)
    {
        if (named.TypeKind is not (TypeKind.Class or TypeKind.Struct))
        {
            return false;
        }

        if (named.IsStatic || named.IsAbstract || named.IsRefLikeType)
        {
            return false;
        }

        if (named.IsTupleType || named.IsAnonymousType)
        {
            return false;
        }

        if (named.SpecialType != SpecialType.None)
        {
            return false;
        }

        if (GetLeafKind(named) != LeafKind.None)
        {
            return false;
        }

        if (IsKnownNonFactType(named))
        {
            return false;
        }

        if (IsAccessorType(named) || ImplementsIFactKey(named))
        {
            return false;
        }

        if (IsFactCollection(named))
        {
            return false;
        }

        if (IsUntypedFact(named) || IsTypedFact(named))
        {
            return false;
        }

        // Do not recurse into generic framework collections or Span/ReadOnlySpan.
        if (IsSpanOrEnumerable(named))
        {
            return false;
        }

        if (named.ContainingNamespace is { IsGlobalNamespace: false } ns)
        {
            string nsName = ns.ToDisplayString();
            if (nsName == "System" || nsName.StartsWith("System.", StringComparison.Ordinal))
            {
                return false;
            }
        }

        return true;
    }

    public static bool IsByteArray(ITypeSymbol type)
    {
        return type is IArrayTypeSymbol
        {
            Rank: 1,
            ElementType.SpecialType: SpecialType.System_Byte,
        };
    }

    public static bool IsUntypedFact(ITypeSymbol type)
    {
        return type is INamedTypeSymbol named
            && GetFullMetadataName(named) == MetadataNames.Fact;
    }

    public static bool IsTypedFact(ITypeSymbol type)
    {
        return type is INamedTypeSymbol named
            && GetFullMetadataName(named.OriginalDefinition) == MetadataNames.FactGeneric;
    }

    public static bool IsAccessorType(ITypeSymbol type)
    {
        return type is INamedTypeSymbol named
            && GetFullMetadataName(named.OriginalDefinition) is MetadataNames.Accessor or MetadataNames.AccessorGeneric;
    }

    /// <summary>Whether the type is a set of facts that a job reads.</summary>
    public static bool IsFactCollection(ITypeSymbol type)
    {
        return type is INamedTypeSymbol named
            && GetFullMetadataName(named.OriginalDefinition) == MetadataNames.FactCollectionGeneric;
    }

    public static bool ImplementsIFactKey(ITypeSymbol type)
    {
        if (type is INamedTypeSymbol named && GetFullMetadataName(named) == MetadataNames.IFactKey)
        {
            return true;
        }

        foreach (INamedTypeSymbol iface in type.AllInterfaces)
        {
            if (GetFullMetadataName(iface) == MetadataNames.IFactKey)
            {
                return true;
            }
        }

        return false;
    }

    public static bool IsCollectionType(ITypeSymbol type)
    {
        if (type.SpecialType == SpecialType.System_String || IsByteArray(type))
        {
            return false;
        }

        if (type is IArrayTypeSymbol)
        {
            return true;
        }

        if (type is INamedTypeSymbol named && IsSpanOrEnumerable(named))
        {
            return true;
        }

        foreach (INamedTypeSymbol iface in type.AllInterfaces)
        {
            if (GetFullMetadataName(iface.OriginalDefinition) == MetadataNames.IEnumerableGeneric)
            {
                return true;
            }
        }

        return false;
    }

    public static bool IsKnownNonFactType(ITypeSymbol type)
    {
        if (GetLeafKind(type) != LeafKind.None)
        {
            return true;
        }

        switch (type.SpecialType)
        {
            case SpecialType.System_Object:
            case SpecialType.System_ValueType:
            case SpecialType.System_Enum:
            case SpecialType.System_Char:
            case SpecialType.System_SByte:
            case SpecialType.System_Byte:
            case SpecialType.System_Int16:
            case SpecialType.System_UInt16:
            case SpecialType.System_UInt32:
            case SpecialType.System_UInt64:
            case SpecialType.System_Decimal:
            case SpecialType.System_Single:
            case SpecialType.System_Double:
            case SpecialType.System_IntPtr:
            case SpecialType.System_UIntPtr:
            case SpecialType.System_DateTime:
                return true;
        }

        if (type is not INamedTypeSymbol named)
        {
            return false;
        }

        string name = GetFullMetadataName(named.OriginalDefinition);
        if (name is
            MetadataNames.TimeOnly
            or MetadataNames.TimeSpan
            or MetadataNames.HashGeneric
            or MetadataNames.FingerprintGeneric
            or MetadataNames.FactKind
            or MetadataNames.FactKindGeneric
            or MetadataNames.FactKindBuilder
            or MetadataNames.FactKindBuilderGeneric
            or MetadataNames.PartitionKey
            or MetadataNames.PartitionKeyGeneric
            or MetadataNames.PartitionKeyBuilder
            or MetadataNames.PartitionKeyValueBuilder
            or MetadataNames.InputFolder
            or MetadataNames.FactCollection
            or MetadataNames.PropertyId
            or MetadataNames.PropertyId1
            or MetadataNames.PropertyId2
            or MetadataNames.OptionalPropertyId1
            or MetadataNames.OptionalPropertyId2)
        {
            return true;
        }

        return false;
    }

    public static bool IsEffectivelyPublic(ITypeSymbol type)
    {
        if (type is IArrayTypeSymbol array)
        {
            bool isElementPublic = IsEffectivelyPublic(array.ElementType);
            return isElementPublic;
        }

        if (type is not INamedTypeSymbol named)
        {
            return true;
        }

        if (named.GetEffectiveAccessibility() != Accessibility.Public)
        {
            return false;
        }

        bool areArgumentsPublic = named.TypeArguments.All(IsEffectivelyPublic);
        return areArgumentsPublic;
    }

    public static bool IsAccessible(Accessibility accessibility)
    {
        return accessibility is Accessibility.Public
            or Accessibility.Internal
            or Accessibility.ProtectedOrInternal;
    }

    public static bool IsAccessible(ITypeSymbol type)
    {
        if (type is IArrayTypeSymbol array)
        {
            if (IsAccessible(array.ElementType))
            {
                return true;
            }

            return false;
        }

        if (type is INamedTypeSymbol named)
        {
            if (IsAccessible(named))
            {
                return true;
            }

            return false;
        }

        return true;
    }

    public static bool IsAccessible(INamedTypeSymbol type)
    {
        for (INamedTypeSymbol? current = type; current is not null; current = current.ContainingType)
        {
            if (current.IsFileLocal || !IsAccessible(current.DeclaredAccessibility))
            {
                return false;
            }

            foreach (ITypeSymbol arg in current.TypeArguments)
            {
                if (!IsAccessible(arg))
                {
                    return false;
                }
            }
        }

        return true;
    }

    public static bool HasTypeParameters(INamedTypeSymbol type)
    {
        for (INamedTypeSymbol? current = type; current is not null; current = current.ContainingType)
        {
            if (current.TypeParameters.Length > 0)
            {
                return true;
            }
        }

        return false;
    }

    public static bool IsOpenGeneric(INamedTypeSymbol type)
    {
        for (INamedTypeSymbol? current = type; current is not null; current = current.ContainingType)
        {
            if (current.IsUnboundGenericType)
            {
                return true;
            }

            foreach (ITypeSymbol arg in current.TypeArguments)
            {
                if (ContainsTypeParameter(arg))
                {
                    return true;
                }
            }
        }

        return false;
    }

    private static bool ContainsTypeParameter(ITypeSymbol type)
    {
        if (type.TypeKind == TypeKind.TypeParameter)
        {
            return true;
        }

        if (type is IArrayTypeSymbol array && ContainsTypeParameter(array.ElementType))
        {
            return true;
        }

        if (type is INamedTypeSymbol named && IsOpenGeneric(named))
        {
            return true;
        }

        return false;
    }

    private static bool IsSpanOrEnumerable(INamedTypeSymbol named)
    {
        string origName = GetFullMetadataName(named.OriginalDefinition);
        return origName is MetadataNames.Span or MetadataNames.ReadOnlySpan or MetadataNames.IEnumerableGeneric;
    }

    public static string GetFullMetadataName(INamespaceOrTypeSymbol symbol)
    {
        if (symbol is ITypeSymbol type && type.ContainingType is { } containing)
        {
            return $"{GetFullMetadataName(containing)}+{symbol.MetadataName}";
        }

        if (symbol.ContainingNamespace is null || symbol.ContainingNamespace.IsGlobalNamespace)
        {
            return symbol.MetadataName;
        }

        return $"{GetFullMetadataName(symbol.ContainingNamespace)}.{symbol.MetadataName}";
    }

    public static string GetNamespace(INamedTypeSymbol symbol)
    {
        if (symbol.ContainingNamespace is { IsGlobalNamespace: false } ns)
        {
            return ns.ToDisplayString(NamespaceFormat);
        }

        return string.Empty;
    }

    public static bool HasAttribute(ISymbol symbol, string attributeMetadataName)
    {
        foreach (AttributeData attr in symbol.GetAttributes())
        {
            if (attr.AttributeClass is { } attrClass
                && GetFullMetadataName(attrClass) == attributeMetadataName)
            {
                return true;
            }
        }

        return false;
    }

    public static string SanitizeIdentifier(string name)
    {
        var sb = new StringBuilder(name.Length);
        foreach (char c in name)
        {
            char mapped = '_';
            if (char.IsLetterOrDigit(c) || c == '_')
            {
                mapped = c;
            }

            sb.Append(mapped);
        }

        return sb.ToString();
    }

    public static string ToParameterName(string memberName)
    {
        if (string.IsNullOrEmpty(memberName))
        {
            return "value";
        }

        string camel = $"{char.ToLowerInvariant(memberName[0])}{memberName.Substring(1)}";
        if (SyntaxFacts.GetKeywordKind(camel) != SyntaxKind.None)
        {
            return $"@{camel}";
        }

        return camel;
    }

    public static string EscapeIdentifier(string name)
    {
        if (SyntaxFacts.GetKeywordKind(name) != SyntaxKind.None)
        {
            return $"@{name}";
        }

        return name;
    }
}
