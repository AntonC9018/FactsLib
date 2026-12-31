using Microsoft.CodeAnalysis;

namespace FactsLib.Shared;

public static class FactsDiagnostics
{
    public static readonly DiagnosticDescriptor CollectionPassedToRecord = Create(
        id: DiagnosticIds.CollectionPassedToRecord,
        title: "Collection passed to Record",
        messageFormat: "Cannot pass a collection of type '{0}' to Record; use RecordRange instead");

    public static readonly DiagnosticDescriptor UntypedFactWithoutKind = Create(
        id: DiagnosticIds.UntypedFactWithoutKind,
        title: "Untyped Fact passed without FactKind",
        messageFormat: "'Fact' is not a declared fact kind; pass the FactKind as the first argument to {0}(kind, facts)");

    public static readonly DiagnosticDescriptor AccessorPassedAsFact = Create(
        id: DiagnosticIds.AccessorPassedAsFact,
        title: "Accessor passed as a fact",
        messageFormat: "Cannot pass '{0}' as a fact; call GetValue() to copy the fact first");

    public static readonly DiagnosticDescriptor FactKeyPassedAsFact = Create(
        id: DiagnosticIds.FactKeyPassedAsFact,
        title: "Fact key passed as a fact",
        messageFormat: "Cannot pass fact key '{0}' as a fact; pass a fact instead, or use Retract to retract a key");

    public static readonly DiagnosticDescriptor NotAFactKind = Create(
        id: DiagnosticIds.NotAFactKind,
        title: "Type is not a declared fact kind",
        messageFormat: "'{0}' is not a declared fact kind; pass an instance of a [FactKind] type or a Fact from Kind.NewFact()");

    public static readonly DiagnosticDescriptor MissingFactKey = Create(
        id: DiagnosticIds.MissingFactKey,
        title: "FactKind is missing a FactKey",
        messageFormat: "Fact kind '{0}' must mark at least one property with [FactKey]");

    public static readonly DiagnosticDescriptor OptionalFactKey = Create(
        id: DiagnosticIds.OptionalFactKey,
        title: "FactKey cannot be optional",
        messageFormat: "Key property '{0}' on fact kind '{1}' cannot be nullable or optional");

    public static readonly DiagnosticDescriptor UnsupportedPropertyType = Create(
        id: DiagnosticIds.UnsupportedPropertyType,
        title: "Unsupported fact property type",
        messageFormat: "Property '{0}' on '{1}' has unsupported type '{2}'");

    public static readonly DiagnosticDescriptor FactFileFactKey = Create(
        id: DiagnosticIds.FactFileFactKey,
        title: "FactKey cannot be FactFile",
        messageFormat: "Key property '{0}' on fact kind '{1}' cannot be FactFile");

    public static readonly DiagnosticDescriptor InvalidFactKind = Create(
        id: DiagnosticIds.InvalidFactKind,
        title: "Invalid FactKind type",
        messageFormat: "Fact kind '{0}' is invalid: {1}");

    public static readonly DiagnosticDescriptor NoAccessibleConstructor = Create(
        id: DiagnosticIds.NoAccessibleConstructor,
        title: "No accessible constructor",
        messageFormat: "Type '{0}' must have an accessible matching constructor or an accessible parameterless constructor");

    public static readonly DiagnosticDescriptor ResultNotDisposed = Create(
        id: DiagnosticIds.ResultNotDisposed,
        title: "Result is never disposed",
        messageFormat: "The result of '{0}' is never disposed; store it in a variable declared with 'using' or 'await using'",
        severity: DiagnosticSeverity.Warning);

    public static readonly DiagnosticDescriptor UnsupportedCondition = Create(
        id: DiagnosticIds.UnsupportedCondition,
        title: "Unsupported expression in a condition",
        messageFormat: "'{0}' cannot be used in a condition: {1}");

    public static readonly DiagnosticDescriptor InvalidFilterMethod = Create(
        id: DiagnosticIds.InvalidFilterMethod,
        title: "Method cannot be a filter",
        messageFormat: "'{0}' cannot be a filter: {1}");

    private static DiagnosticDescriptor Create(
        string id,
        string title,
        string messageFormat,
        DiagnosticSeverity severity = DiagnosticSeverity.Error)
    {
        return new DiagnosticDescriptor(
            id: id,
            title: title,
            messageFormat: messageFormat,
            category: DiagnosticIds.Category,
            defaultSeverity: severity,
            isEnabledByDefault: true);
    }
}
