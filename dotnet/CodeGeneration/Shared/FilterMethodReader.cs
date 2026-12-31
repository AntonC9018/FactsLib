using System.Collections.Immutable;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.Operations;
using SourceGeneration.Models;

namespace FactsLib.Shared;

/// <summary>Reads a method that is a filter. The generator writes what it returns, and the analyzer reports the rest.</summary>
public sealed class FilterMethodReader
{
    private static readonly SymbolDisplayFormat TypeFormat = SymbolDisplayFormat.FullyQualifiedFormat
        .AddMiscellaneousOptions(SymbolDisplayMiscellaneousOptions.IncludeNullableReferenceTypeModifier);

    private readonly Action<Diagnostic> _report;
    private readonly IParameterSymbol _fact;
    private readonly ImmutableArray<LeafPropertyModel> _leaves;
    private readonly ImmutableArray<FilterValueModel>.Builder _values = ImmutableArray.CreateBuilder<FilterValueModel>();
    private readonly ImmutableArray<FilterStepModel>.Builder _steps = ImmutableArray.CreateBuilder<FilterStepModel>();
    private bool _usesOnlyKey = true;
    private bool _hasError;

    private FilterMethodReader(
        Action<Diagnostic> report,
        IParameterSymbol fact,
        ImmutableArray<LeafPropertyModel> leaves)
    {
        _report = report;
        _fact = fact;
        _leaves = leaves;
    }

    /// <summary>Returns null if the engine cannot check the method, after reporting why.</summary>
    public static FilterMethodModel? Read(
        IMethodSymbol method,
        IMethodBodyOperation body,
        Compilation compilation,
        Action<Diagnostic> report)
    {
        if (FindProblem(method) is { } problem)
        {
            ReportMethod(problem);
            return null;
        }

        IParameterSymbol fact = method.Parameters[0];
        if (fact.Type is not INamedTypeSymbol factType
            || !TypeClassification.HasAttribute(factType, MetadataNames.FactKindAttribute))
        {
            ReportMethod("its first parameter must be a fact, whose type has the attribute FactKind");
            return null;
        }

        IBlockOperation? block = body.ExpressionBody ?? body.BlockBody;
        if (block?.Operations is not [IReturnOperation { ReturnedValue: { } condition }])
        {
            ReportMethod("it must only return a condition");
            return null;
        }

        // The analyzer of fact types reports what is wrong with the type.
        if (FactTypeReader.AnalyzeFactKind(factType, compilation).Model is not { } kind)
        {
            return null;
        }

        var checker = new ConditionChecker(compilation, report, ConditionForm.Query, fact: fact, earlier: null);
        checker.Check(condition);
        if (checker.HasError)
        {
            return null;
        }

        ImmutableArray<LeafPropertyModel> leaves = kind.Object.Leaves.AsImmutableArray();
        var reader = new FilterMethodReader(report, fact, leaves);
        reader.ReadCondition(condition);
        if (reader._hasError)
        {
            return null;
        }

        TypeDeclarationPath containingType = TypeDeclarationPath.FromExisting(method.ContainingType);
        IEnumerable<string> parameters = method.Parameters
            .Skip(1)
            .Select(WriteParameter);
        IEnumerable<string> parameterTypes = method.Parameters.Select(static p => p.Type.ToDisplayString(TypeFormat));
        string accessibility = SyntaxFacts.GetText(method.DeclaredAccessibility);
        string name = TypeClassification.EscapeIdentifier(method.Name);
        string factTypeName = TypeClassification.GetGlobalTypeName(factType);
        string joinedParameters = string.Join(", ", parameters);
        string joinedTypes = string.Join(", ", parameterTypes);
        ImmutableArray<FilterValueModel> values = reader._values.ToImmutable();
        ImmutableArray<FilterStepModel> steps = reader._steps.ToImmutable();
        return new FilterMethodModel(
            ContainingType: containingType,
            Accessibility: accessibility,
            Name: name,
            FactType: factTypeName,
            Parameters: joinedParameters,
            ParameterTypes: joinedTypes,
            Values: values,
            Steps: steps,
            UsesOnlyKey: reader._usesOnlyKey);

        void ReportMethod(string reason)
        {
            var diagnostic = Diagnostic.Create(
                FactsDiagnostics.InvalidFilterMethod,
                method.Locations[0],
                method.Name,
                reason);
            report(diagnostic);
        }
    }

    private static string? FindProblem(IMethodSymbol method)
    {
        if (!method.IsStatic)
        {
            return "it must be static";
        }

        if (method.ReturnType.SpecialType != SpecialType.System_Boolean)
        {
            return "it must return bool";
        }

        if (method.IsGenericMethod || TypeClassification.HasTypeParameters(method.ContainingType))
        {
            return "neither it nor its type can be generic";
        }

        for (INamedTypeSymbol? type = method.ContainingType; type is not null; type = type.ContainingType)
        {
            // TypeDeclarationPath writes them as other structs, which does not compile.
            if (type is { IsRecord: true, IsValueType: true })
            {
                return "it cannot be in a record struct";
            }
        }

        if (method.Parameters.Length == 0)
        {
            return "its first parameter must be a fact, whose type has the attribute FactKind";
        }

        if (method.Parameters.Any(static parameter => parameter.RefKind != RefKind.None || parameter.IsParams))
        {
            return "its parameters cannot be `ref`, `in`, `out` or `params`";
        }

        return null;
    }

    private static string WriteParameter(IParameterSymbol parameter)
    {
        string type = parameter.Type.ToDisplayString(TypeFormat);
        string written = $"{type} {TypeClassification.EscapeIdentifier(parameter.Name)}";
        if (!parameter.HasExplicitDefaultValue)
        {
            return written;
        }

        return $"{written} = {WriteConstant(type, parameter.ExplicitDefaultValue)}";
    }

    private void ReadCondition(IOperation condition)
    {
        switch (condition)
        {
            case IUnaryOperation negation:
                ReadCondition(negation.Operand);
                AddStep(FilterStepKind.Not);
                return;
            case IBinaryOperation { OperatorKind: BinaryOperatorKind.ConditionalAnd } both:
                ReadCondition(both.LeftOperand);
                ReadCondition(both.RightOperand);
                AddStep(FilterStepKind.And);
                return;
            case IBinaryOperation { OperatorKind: BinaryOperatorKind.ConditionalOr } either:
                ReadCondition(either.LeftOperand);
                ReadCondition(either.RightOperand);
                AddStep(FilterStepKind.Or);
                return;
            case IBinaryOperation comparison:
                ReadComparison(comparison);
                if (comparison.OperatorKind == BinaryOperatorKind.NotEquals)
                {
                    AddStep(FilterStepKind.Not);
                }

                return;
            default:
                throw new InvalidOperationException("The checker accepted a condition that cannot be read.");
        }
    }

    private void ReadComparison(IBinaryOperation comparison)
    {
        (IOperation searched, IOperation value) = ReadPath(comparison.LeftOperand) is not null
            ? (comparison.LeftOperand, comparison.RightOperand)
            : (comparison.RightOperand, comparison.LeftOperand);
        if (ReadPath(searched) is not { } path)
        {
            Report(searched, "it is not a property of the fact");
            return;
        }

        if (value.ConstantValue is { HasValue: true, Value: null })
        {
            LeafPropertyModel missing = FindRequiredLeaf(path);
            _usesOnlyKey &= missing.IsKey;
            AddStep(FilterStepKind.IsMissing, missing.FlatName);
            return;
        }

        LeafPropertyModel leaf = FindLeaf(path);
        _usesOnlyKey &= leaf.IsKey;
        IOperation searchedMember = Unwrap(searched);
        ITypeSymbol searchedType = TypeClassification.UnwrapNullableType(searchedMember.Type!).Underlying;
        ITypeSymbol valueType = TypeClassification.UnwrapNullableType(value.Type!).Underlying;
        bool isEnum = searchedType.TypeKind == TypeKind.Enum;
        if (isEnum && !SymbolEqualityComparer.Default.Equals(searchedType, valueType))
        {
            string typeName = TypeClassification.GetShortTypeName(searchedType);
            Report(value, $"compare the property with a value of its type, {typeName}");
            return;
        }

        if (WriteValue(value) is not { } expression)
        {
            Report(value, "it must be a constant, a parameter or a member of one. Pass what is computed as a parameter");
            return;
        }

        IOperation original = Unwrap(value);
        if (!leaf.IsOptional && MayBeNull(original))
        {
            Report(value, "it may be null, but the property never is");
            return;
        }

        string type = value.Type!.ToDisplayString(TypeFormat);
        var model = new FilterValueModel(Type: type, Expression: expression);
        _values.Add(model);
        AddStep(FilterStepKind.EqualTo, leaf.FlatName, valueIndex: _values.Count - 1);
    }

    /// <summary>Returns the members that lead from the fact to a property, or null if it does not start there.</summary>
    private ImmutableArray<string>? ReadPath(IOperation operand)
    {
        var path = new Stack<string>();
        IOperation current = Unwrap(operand);
        while (current is IMemberReferenceOperation { Instance: { } instance } member)
        {
            path.Push(member.Member.Name);
            current = Unwrap(instance);
        }

        if (current is IParameterReferenceOperation reference
            && SymbolEqualityComparer.Default.Equals(reference.Parameter, _fact))
        {
            return path.ToImmutableArray();
        }

        return null;
    }

    private LeafPropertyModel FindLeaf(ImmutableArray<string> path)
    {
        string name = string.Join(".", path);
        LeafPropertyModel? leaf = _leaves.FirstOrDefault(leaf => leaf.FlatName == name);
        if (leaf is not null)
        {
            return leaf;
        }

        // The hash of a file is not a property of its own.
        string fileName = string.Join(".", path.RemoveAt(path.Length - 1));
        return _leaves.First(leaf => leaf.FlatName == fileName);
    }

    /// <summary>Finds the property that is missing exactly if a member is null, which can be an object.</summary>
    private LeafPropertyModel FindRequiredLeaf(ImmutableArray<string> path)
    {
        string name = string.Join(".", path);
        return _leaves.First(leaf => leaf.FlatName == name || IsRequiredPart(leaf));

        bool IsRequiredPart(LeafPropertyModel leaf)
        {
            bool isPart = leaf.FlatName.StartsWith($"{name}.", StringComparison.Ordinal);
            bool isRequired = leaf.AccessPath
                .AsImmutableArray()
                .Skip(path.Length)
                .All(static step => !step.IsOptional);
            return isPart && isRequired;
        }
    }

    /// <summary>Writes a value so that it means the same in another file, or returns null if it is computed.</summary>
    private static string? WriteValue(IOperation value)
    {
        if (value.ConstantValue is { HasValue: true, Value: var constant })
        {
            string type = value.Type!.ToDisplayString(TypeFormat);
            return WriteConstant(type, constant);
        }

        switch (value)
        {
            case IConversionOperation conversion when WriteValue(conversion.Operand) is { } operand:
                return $"({conversion.Type!.ToDisplayString(TypeFormat)})({operand})";
            case IParameterReferenceOperation parameter:
                return TypeClassification.EscapeIdentifier(parameter.Parameter.Name);
            case IFieldReferenceOperation or IPropertyReferenceOperation { Arguments.IsEmpty: true }:
                var member = (IMemberReferenceOperation) value;
                string name = TypeClassification.EscapeIdentifier(member.Member.Name);
                if (member.Instance is null)
                {
                    return $"{TypeClassification.GetGlobalTypeName(member.Member.ContainingType)}.{name}";
                }

                if (WriteValue(member.Instance) is { } owner)
                {
                    return $"{owner}.{name}";
                }

                return null;
            default:
                return null;
        }
    }

    private static string WriteConstant(string type, object? value)
    {
        if (value is null)
        {
            return "default";
        }

        string literal = SymbolDisplay.FormatPrimitive(value, quoteStrings: true, useHexadecimalNumbers: false)!;
        return $"({type})({literal})";
    }

    private static bool MayBeNull(IOperation value)
    {
        ITypeSymbol? declared = value switch
        {
            IParameterReferenceOperation parameter => parameter.Parameter.Type,
            IPropertyReferenceOperation property => property.Property.Type,
            IFieldReferenceOperation field => field.Field.Type,
            _ => null,
        };
        return declared is not null && TypeClassification.UnwrapNullableType(declared).IsOptional;
    }

    private static IOperation Unwrap(IOperation operation)
    {
        IOperation current = operation;
        while (current is IConversionOperation conversion)
        {
            current = conversion.Operand;
        }

        return current;
    }

    private void AddStep(FilterStepKind kind, string? property = null, int valueIndex = -1)
    {
        var step = new FilterStepModel(kind, Property: property, ValueIndex: valueIndex);
        _steps.Add(step);
    }

    private void Report(IOperation operation, string reason)
    {
        _hasError = true;
        var diagnostic = Diagnostic.Create(
            FactsDiagnostics.UnsupportedCondition,
            operation.Syntax.GetLocation(),
            operation.Syntax.ToString(),
            reason);
        _report(diagnostic);
    }
}
