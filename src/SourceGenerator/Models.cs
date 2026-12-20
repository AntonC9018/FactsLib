using SourceGeneration.Helpers;

namespace FactsLib.SourceGenerator;

internal sealed record AccessStepModel(string MemberName, bool IsOptional);

internal sealed record LeafPropertyModel(
    string FlatName,
    string GlobalTypeName,
    bool IsInPlace,
    bool IsOptional,
    bool IsKey,
    EquatableArray<AccessStepModel> AccessPath);

internal sealed record MemberModel(
    string Name,
    string GlobalTypeName,
    bool IsOptional,
    bool IsInPlace,
    bool IsNested,
    bool IsKey,
    int LeafStartIndex,
    int LeafCount);

internal sealed record CtorArgModel(
    string MemberName,
    bool IsInPlace,
    bool IsOptional,
    int LeafStartIndex);

internal sealed record ObjectModel(
    string MetadataKey,
    string ShortName,
    string GlobalTypeName,
    string Namespace,
    bool IsPublic,
    bool UseObjectInitializer,
    EquatableArray<CtorArgModel> CtorArgs,
    EquatableArray<CtorArgModel> InitMembers,
    EquatableArray<MemberModel> Members,
    EquatableArray<LeafPropertyModel> Leaves);

internal sealed record KeyMemberModel(
    string MemberName,
    string ParamName,
    string GlobalTypeName,
    bool IsInPlace,
    bool IsNested,
    EquatableArray<LeafPropertyModel> Leaves);

internal sealed record FactKindModel(
    ObjectModel Object,
    EquatableArray<KeyMemberModel> Keys,
    EquatableArray<ObjectModel> NestedTypes);

internal sealed record PartitionKeyModel(
    string MetadataKey,
    string ShortName,
    string GlobalTypeName,
    EquatableArray<LeafPropertyModel> Leaves);
