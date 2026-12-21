using FactsLib.Shared;
using Microsoft.CodeAnalysis;

namespace FactsLib.SourceGenerator;

internal static class FactsDiagnostics
{
    public static readonly DiagnosticDescriptor CollectionPassedToRecord = new(
        id: DiagnosticIds.CollectionPassedToRecord,
        title: "Collection passed to Record",
        messageFormat: "Cannot pass a collection of type '{0}' to Record; use RecordRange instead",
        category: DiagnosticIds.Category,
        defaultSeverity: DiagnosticSeverity.Error,
        isEnabledByDefault: true);

    public static readonly DiagnosticDescriptor UntypedFactWithoutKind = new(
        id: DiagnosticIds.UntypedFactWithoutKind,
        title: "Untyped Fact passed without FactKind",
        messageFormat: "'Fact' is not a declared fact kind; pass the FactKind as the first argument to {0}(kind, facts)",
        category: DiagnosticIds.Category,
        defaultSeverity: DiagnosticSeverity.Error,
        isEnabledByDefault: true);

    public static readonly DiagnosticDescriptor AccessorPassedAsFact = new(
        id: DiagnosticIds.AccessorPassedAsFact,
        title: "Accessor passed as a fact",
        messageFormat: "Cannot pass '{0}' as a fact; call GetValue() to copy the fact first",
        category: DiagnosticIds.Category,
        defaultSeverity: DiagnosticSeverity.Error,
        isEnabledByDefault: true);

    public static readonly DiagnosticDescriptor FactKeyPassedAsFact = new(
        id: DiagnosticIds.FactKeyPassedAsFact,
        title: "Fact key passed as a fact",
        messageFormat: "Cannot pass fact key '{0}' as a fact; pass a fact instead, or use Retract to retract a key",
        category: DiagnosticIds.Category,
        defaultSeverity: DiagnosticSeverity.Error,
        isEnabledByDefault: true);

    public static readonly DiagnosticDescriptor NotAFactKind = new(
        id: DiagnosticIds.NotAFactKind,
        title: "Type is not a declared fact kind",
        messageFormat: "'{0}' is not a declared fact kind; pass an instance of a [FactKind] type or a Fact from Kind.NewFact()",
        category: DiagnosticIds.Category,
        defaultSeverity: DiagnosticSeverity.Error,
        isEnabledByDefault: true);

    public static readonly DiagnosticDescriptor MissingFactKey = new(
        id: DiagnosticIds.MissingFactKey,
        title: "FactKind is missing a FactKey",
        messageFormat: "Fact kind '{0}' must mark at least one property with [FactKey]",
        category: DiagnosticIds.Category,
        defaultSeverity: DiagnosticSeverity.Error,
        isEnabledByDefault: true);

    public static readonly DiagnosticDescriptor OptionalFactKey = new(
        id: DiagnosticIds.OptionalFactKey,
        title: "FactKey cannot be optional",
        messageFormat: "Key property '{0}' on fact kind '{1}' cannot be nullable or optional",
        category: DiagnosticIds.Category,
        defaultSeverity: DiagnosticSeverity.Error,
        isEnabledByDefault: true);

    public static readonly DiagnosticDescriptor UnsupportedPropertyType = new(
        id: DiagnosticIds.UnsupportedPropertyType,
        title: "Unsupported fact property type",
        messageFormat: "Property '{0}' on '{1}' has unsupported type '{2}'",
        category: DiagnosticIds.Category,
        defaultSeverity: DiagnosticSeverity.Error,
        isEnabledByDefault: true);

    public static readonly DiagnosticDescriptor FileContentFactKey = new(
        id: DiagnosticIds.FileContentFactKey,
        title: "FactKey cannot be FileContent",
        messageFormat: "Key property '{0}' on fact kind '{1}' cannot be FileContent",
        category: DiagnosticIds.Category,
        defaultSeverity: DiagnosticSeverity.Error,
        isEnabledByDefault: true);

    public static readonly DiagnosticDescriptor InvalidFactKind = new(
        id: DiagnosticIds.InvalidFactKind,
        title: "Invalid FactKind type",
        messageFormat: "Fact kind '{0}' is invalid: {1}",
        category: DiagnosticIds.Category,
        defaultSeverity: DiagnosticSeverity.Error,
        isEnabledByDefault: true);

    public static readonly DiagnosticDescriptor NoAccessibleConstructor = new(
        id: DiagnosticIds.NoAccessibleConstructor,
        title: "No accessible constructor",
        messageFormat: "Type '{0}' must have an accessible matching constructor or an accessible parameterless constructor",
        category: DiagnosticIds.Category,
        defaultSeverity: DiagnosticSeverity.Error,
        isEnabledByDefault: true);
}
