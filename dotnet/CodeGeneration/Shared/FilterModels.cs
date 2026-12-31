using SourceGeneration.Helpers;
using SourceGeneration.Models;

namespace FactsLib.Shared;

public enum FilterStepKind
{
    EqualTo,
    IsMissing,
    And,
    Or,
    Not,
}

/// <param name="Kind">What it adds to the filter, or does with the last conditions.</param>
/// <param name="Property">The property that a comparison reads.</param>
/// <param name="ValueIndex">Which value it is compared with.</param>
public sealed record FilterStepModel(FilterStepKind Kind, string? Property = null, int ValueIndex = -1);

/// <param name="Type">The type that it is compared as.</param>
/// <param name="Expression">Reads it from the parameters of the method.</param>
public sealed record FilterValueModel(string Type, string Expression);

/// <summary>A method that is a filter.</summary>
/// <param name="ContainingType">The type that gets the overload.</param>
/// <param name="Accessibility">The keywords for it, which are those of the method.</param>
/// <param name="Name">The name of the method.</param>
/// <param name="FactType">The type of its first parameter.</param>
/// <param name="Parameters">The other parameters, as they are written.</param>
/// <param name="ParameterTypes">Their types, which tell apart methods of the same name.</param>
/// <param name="Values">What properties are compared with.</param>
/// <param name="Steps">The conditions, each after those that it joins.</param>
/// <param name="UsesOnlyKey">Whether it can be checked with only the key of a fact.</param>
public sealed record FilterMethodModel(
    TypeDeclarationPath ContainingType,
    string Accessibility,
    string Name,
    string FactType,
    string Parameters,
    string ParameterTypes,
    EquatableArray<FilterValueModel> Values,
    EquatableArray<FilterStepModel> Steps,
    bool UsesOnlyKey);
