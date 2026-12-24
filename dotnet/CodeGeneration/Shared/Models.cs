using SourceGeneration.Helpers;

namespace FactsLib.Shared;

public sealed record AccessStepModel(string MemberName, bool IsOptional);

public sealed record LeafPropertyModel(
    string FlatName,
    string GlobalTypeName,
    bool IsInPlace,
    bool IsOptional,
    bool IsKey,
    EquatableArray<AccessStepModel> AccessPath)
{
    /// <summary>Whether it holds the bytes of a file, which are compared by their hash.</summary>
    public bool IsFile => GlobalTypeName is "global::FactsLib.FileContent" or "byte[]";
}

public sealed record MemberModel(
    string Name,
    string GlobalTypeName,
    bool IsOptional,
    bool IsInPlace,
    bool IsNested,
    bool IsKey,
    bool IsPublic,
    int LeafStartIndex,
    int LeafCount);

public sealed record CtorArgModel(
    string MemberName,
    bool IsInPlace,
    bool IsOptional,
    int LeafStartIndex);

/// <summary>The class with the properties that extend the accessor of a type, or the inputs of a job.</summary>
public sealed record AccessorExtension(
    string OwnerKey,
    bool IsPublic,
    bool IsInReference)
{
    public static string BuildClassName(string ownerKey)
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
}

public sealed record ObjectModel(
    string ShortName,
    string GlobalTypeName,
    string Namespace,
    AccessorExtension Extension,
    bool UseObjectInitializer,
    EquatableArray<CtorArgModel> CtorArgs,
    EquatableArray<CtorArgModel> InitMembers,
    EquatableArray<MemberModel> Members,
    EquatableArray<LeafPropertyModel> Leaves);

public sealed record KeyMemberModel(
    string MemberName,
    string ParamName,
    string GlobalTypeName,
    bool IsInPlace,
    bool IsNested,
    bool IsPublic,
    EquatableArray<LeafPropertyModel> Leaves);

public sealed record FactKindModel(
    ObjectModel Object,
    EquatableArray<KeyMemberModel> Keys,
    EquatableArray<ObjectModel> NestedTypes);

public sealed record PartitionKeyModel(
    string ShortName,
    string GlobalTypeName,
    EquatableArray<LeafPropertyModel> Leaves);

/// <param name="Name">The name of the member.</param>
/// <param name="GlobalTypeName">The type of the fact, without <c>?</c>.</param>
/// <param name="IsPublic">Whether both the member and the type are public.</param>
/// <param name="Count">How many facts it reads. Null if it is unknown whether it may read none, because nullable
/// reference types are disabled.</param>
public sealed record InputMemberModel(string Name, string GlobalTypeName, bool IsPublic, InputCount? Count);

public enum InputCount
{
    One,
    Optional,
    Set,
}

/// <summary>What the jobs of a rule read, with the members that are a fact or a set of facts.</summary>
public sealed record InputsModel(
    string GlobalTypeName,
    string Namespace,
    AccessorExtension Extension,
    EquatableArray<InputMemberModel> Members);

public enum OutputCount
{
    One,
    Optional,
    Many,
}

public sealed record OutputMemberModel(string Name, string GlobalTypeName, OutputCount Count);

/// <summary>What a job of a rule makes, if that is a type whose members are facts.</summary>
public sealed record OutputsModel(
    string ShortName,
    string GlobalTypeName,
    bool IsReferenceType,
    EquatableArray<OutputMemberModel> Members);
