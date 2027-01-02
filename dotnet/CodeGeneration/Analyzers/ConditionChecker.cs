using System.Collections.Immutable;
using FactsLib.Shared;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.Diagnostics;
using Microsoft.CodeAnalysis.Operations;

namespace FactsLib.Analyzers;

/// <summary>Checks one condition, by the rules of LookupConditionReader and LambdaFilterCompiler.</summary>
internal sealed class ConditionChecker
{
    private const string NotAPropertyReason = "it is not a property of a fact";

    private readonly OperationAnalysisContext _context;
    private readonly ConditionForm _form;
    private readonly IAnonymousFunctionOperation _lambda;
    private readonly bool _isFilter;
    private readonly IParameterSymbol _fact;
    /// <summary>What the fact can be compared with, or null in a filter.</summary>
    private readonly IParameterSymbol? _earlier;
    private readonly string _usesSetReason;
    private bool _comparesFacts;
    private bool _hasError;

    public ConditionChecker(OperationAnalysisContext context, ConditionForm form, IAnonymousFunctionOperation lambda)
    {
        _context = context;
        _form = form;
        _lambda = lambda;
        ImmutableArray<IParameterSymbol> parameters = lambda.Symbol.Parameters;
        _fact = parameters[parameters.Length - 1];
        _isFilter = form is ConditionForm.Facts or ConditionForm.Jobs;
        _earlier = _isFilter ? null : parameters[0];
        _usesSetReason = form == ConditionForm.Jobs
            ? "it uses a set, but only the key of the anchor can be used"
            : "it uses a set. Use Match to compare with its facts";
    }

    public void Check()
    {
        if (_lambda.Body.Operations is not [IReturnOperation { ReturnedValue: { } body }])
        {
            return;
        }

        CheckCondition(body);
        if (_form == ConditionForm.Match && !_comparesFacts && !_hasError)
        {
            Report(body, "it does not compare the fact to find with the one of the earlier set");
        }
    }

    private void CheckCondition(IOperation condition)
    {
        switch (condition)
        {
            case IInvalidOperation:
                // The compiler reports it.
                _hasError = true;
                return;
            case IBinaryOperation { OperatorKind: BinaryOperatorKind.ConditionalAnd } both:
                CheckCondition(both.LeftOperand);
                CheckCondition(both.RightOperand);
                return;
            case IBinaryOperation { OperatorKind: BinaryOperatorKind.ConditionalOr } either when _isFilter:
                CheckCondition(either.LeftOperand);
                CheckCondition(either.RightOperand);
                return;
            case IUnaryOperation { OperatorKind: UnaryOperatorKind.Not } negation when _isFilter:
                CheckCondition(negation.Operand);
                return;
            case IBinaryOperation { OperatorKind: BinaryOperatorKind.Equals or BinaryOperatorKind.NotEquals } comparison:
                CheckComparison(comparison);
                return;
            default:
                string joined = _isFilter ? "`&&`, `||` and `!`" : "`&&`";
                Report(condition, $"only `==` and `!=` are supported, joined with {joined}");
                return;
        }
    }

    private void CheckComparison(IBinaryOperation comparison)
    {
        IOperation left = comparison.LeftOperand;
        IOperation right = comparison.RightOperand;
        bool isLeftFact = Uses(left, _fact);
        bool isRightFact = Uses(right, _fact);
        if (isLeftFact && isRightFact)
        {
            string reason = _form == ConditionForm.Jobs
                ? "both sides use the inputs. Compare the key of the anchor with a value"
                : "both sides use the same fact";
            Report(comparison, reason);
            return;
        }

        if (!isLeftFact && !isRightFact)
        {
            CheckEarlierNullCheck(comparison);
            return;
        }

        (IOperation searched, IOperation other) = isLeftFact ? (left, right) : (right, left);
        bool isNullCheck = IsNull(other);
        if (ReadMember(searched, _fact, isNullCheck) is not { } member)
        {
            return;
        }

        if (isNullCheck)
        {
            CheckNullable(member);
            return;
        }

        if (_earlier is null || !Uses(other, _earlier))
        {
            CheckConstant(member);
            return;
        }

        if (ReadMember(other, _earlier, isNullCheck: false) is not { } source)
        {
            return;
        }

        _comparesFacts = true;
        CheckComparable(member);
        if (member.IsFileHash != source.IsFileHash)
        {
            Report(comparison, "the hash of a file can only be compared with that of another file");
            return;
        }

        // C# converts one of them, but their saved values are compared.
        if (!SymbolEqualityComparer.Default.Equals(member.Type, source.Type))
        {
            string searchedType = TypeClassification.GetShortTypeName(member.Type);
            string sourceType = TypeClassification.GetShortTypeName(source.Type);
            Report(comparison, $"'{searched.Syntax}' has the type {searchedType}, but '{other.Syntax}' has {sourceType}");
            return;
        }

        if (comparison.OperatorKind == BinaryOperatorKind.NotEquals && FindLeaves(member.Type) is { Length: > 1 })
        {
            Report(
                comparison,
                $"'{searched.Syntax}' has several properties, which differ if one of them does, and `||` cannot be used");
        }
    }

    /// <summary>Checks a comparison that does not use the fact to find.</summary>
    private void CheckEarlierNullCheck(IBinaryOperation comparison)
    {
        if (_earlier is null)
        {
            Report(comparison, "it does not use the fact");
            return;
        }

        (IOperation source, IOperation other) = Uses(comparison.LeftOperand, _earlier)
            ? (comparison.LeftOperand, comparison.RightOperand)
            : (comparison.RightOperand, comparison.LeftOperand);
        if (!Uses(source, _earlier) || !IsNull(other))
        {
            Report(
                comparison,
                "it does not use the fact to find, without which an earlier fact can only be compared with a literal `null`");
            return;
        }

        if (ReadMember(source, _earlier, isNullCheck: true) is { } member)
        {
            CheckNullable(member);
        }
    }

    private void CheckConstant(FactMember member)
    {
        if (_form == ConditionForm.Match)
        {
            Report(member.Operation, "a match compares two facts. Use Where to compare with a value");
            return;
        }

        if (FindLeaves(member.Type) is not null)
        {
            Report(member.Operation, "it is an object. Compare each of its properties with a value");
            return;
        }

        CheckComparable(member);
    }

    private void CheckComparable(FactMember member)
    {
        bool hasFile = FindLeaves(member.Type) is { } leaves
            ? leaves.Any(static leaf => leaf.IsFile)
            : TypeClassification.IsByteArray(member.Type) || TypeClassification.IsFactFile(member.Type);
        if (hasFile)
        {
            Report(member.Operation, "files are compared by their hash");
        }
    }

    private void CheckNullable(FactMember member)
    {
        if (!member.MayBeNull)
        {
            Report(member.Operation, "it always has a value, so it cannot be compared with `null`");
            return;
        }

        if (FindLeaves(member.Type) is { } leaves && leaves.All(static leaf => leaf.IsOptional))
        {
            Report(member.Operation, "each of its properties may be null. Compare those with `null` instead");
        }
    }

    /// <summary>
    /// Reads a member of a fact, such as <c>page.Key.Pdf</c> or <c>Facts.GetValue(page, id)</c>. Reports anything
    /// else, and returns null for it.
    /// </summary>
    private FactMember? ReadMember(IOperation operand, IParameterSymbol parameter, bool isNullCheck)
    {
        // From the fact to the member, but the input that has the fact comes first if the parameter is all inputs.
        var types = new Stack<ITypeSymbol>();
        bool isFileHash = false;
        IOperation current = operand;
        while (true)
        {
            switch (current)
            {
                case IConversionOperation conversion:
                    if (!IsSupported(conversion, isNullCheck))
                    {
                        Report(operand, "it is converted to another type");
                        return null;
                    }

                    current = conversion.Operand;
                    continue;
                case IPropertyReferenceOperation { Instance: { } instance } property when IsNullableValue(property.Property):
                    if (_isFilter)
                    {
                        Report(operand, "it fails if there is no value. Compare it without `.Value`");
                        return null;
                    }

                    current = instance;
                    continue;
                case IPropertyReferenceOperation { Instance: { } instance } property when IsFileHash(property.Property):
                    isFileHash = true;
                    types.Push(property.Property.Type);
                    current = instance;
                    continue;
                case IMemberReferenceOperation { Instance: { } instance } member when FactTypeReader.IsSavedMember(member.Member):
                    types.Push(GetDeclaredType(member.Member));
                    current = instance;
                    continue;
                case IInvocationOperation call when IsFactsGetValue(call.TargetMethod):
                    IOperation id = call.Arguments[1].Value;
                    if (Uses(id, _fact) || UsesEarlier(id))
                    {
                        Report(id, "a property id must not depend on a fact");
                        return null;
                    }

                    types.Push(call.TargetMethod.ReturnType);
                    current = call.Arguments[0].Value;
                    continue;
                case IParameterReferenceOperation reference
                    when SymbolEqualityComparer.Default.Equals(reference.Parameter, parameter):
                    bool isEarlier = SymbolEqualityComparer.Default.Equals(parameter, _earlier);
                    bool isInput = _form == ConditionForm.Jobs || (_form == ConditionForm.Where && isEarlier);
                    FactMember? found = NewMember(operand, types, isFileHash: isFileHash, isInput: isInput);
                    return found;
                default:
                    string reason = UsesSet(operand) ? _usesSetReason : NotAPropertyReason;
                    Report(operand, reason);
                    return null;
            }
        }
    }

    private FactMember? NewMember(
        IOperation operand,
        Stack<ITypeSymbol> types,
        bool isFileHash,
        bool isInput)
    {
        if (isInput && types.Count > 0)
        {
            ITypeSymbol input = types.Pop();
            if (TypeClassification.IsFactCollection(input))
            {
                Report(operand, _usesSetReason);
                return null;
            }
        }

        if (types.Count == 0)
        {
            Report(operand, NotAPropertyReason);
            return null;
        }

        ITypeSymbol underlying = TypeClassification.UnwrapNullableType(types.Last()).Underlying;
        bool mayBeNull = types.Any(static type => TypeClassification.UnwrapNullableType(type).IsOptional);
        return new FactMember(operand, underlying, IsFileHash: isFileHash, MayBeNull: mayBeNull);
    }

    /// <summary>Returns the type of a property or field, which does not depend on a <c>!</c> after it.</summary>
    private static ITypeSymbol GetDeclaredType(ISymbol member)
    {
        if (member is IPropertySymbol property)
        {
            return property.Type;
        }

        return ((IFieldSymbol) member).Type;
    }

    private static bool IsFileHash(IPropertySymbol property)
    {
        return property.Name == "Hash" && TypeClassification.IsFactFile(property.ContainingType);
    }

    private ImmutableArray<LeafPropertyModel>? FindLeaves(ITypeSymbol type)
    {
        if (type is INamedTypeSymbol named && TypeClassification.IsNestedCompositeCandidate(named))
        {
            ImmutableArray<LeafPropertyModel>? leaves = FactTypeReader.ReadLeaves(named, _context.Compilation);
            return leaves;
        }

        return null;
    }

    /// <summary>Whether a value is equal to another exactly if it is after the conversion.</summary>
    private bool IsSupported(IConversionOperation conversion, bool isNullCheck)
    {
        if (conversion.OperatorMethod is not null || conversion.Type is null || conversion.Operand.Type is null)
        {
            return false;
        }

        if (conversion.Type.SpecialType == SpecialType.System_Object)
        {
            return isNullCheck;
        }

        UnwrappedType from = TypeClassification.UnwrapNullableType(conversion.Operand.Type);
        UnwrappedType to = TypeClassification.UnwrapNullableType(conversion.Type);
        if (from.IsValueType && from.IsOptional && !to.IsOptional)
        {
            return false;
        }

        if (SymbolEqualityComparer.Default.Equals(from.Underlying, to.Underlying))
        {
            return true;
        }

        ITypeSymbol fromCore = GetInteger(from.Underlying);
        ITypeSymbol toCore = GetInteger(to.Underlying);
        bool areBothEnums = from.Underlying.TypeKind == TypeKind.Enum && to.Underlying.TypeKind == TypeKind.Enum;
        if (areBothEnums)
        {
            return false;
        }

        if (SymbolEqualityComparer.Default.Equals(fromCore, toCore))
        {
            return true;
        }

        if (!IsInteger(fromCore) || !IsInteger(toCore))
        {
            return false;
        }

        CommonConversion widening = _context.Compilation.ClassifyCommonConversion(
            source: fromCore,
            destination: toCore);
        if (widening.IsImplicit)
        {
            return true;
        }

        return false;
    }

    /// <summary>Returns the type that an enum is saved as in C#, or the type itself.</summary>
    private static ITypeSymbol GetInteger(ITypeSymbol type)
    {
        if (type is INamedTypeSymbol { EnumUnderlyingType: { } underlying })
        {
            return underlying;
        }

        return type;
    }

    private static bool IsInteger(ITypeSymbol type)
    {
        bool isInteger = type.SpecialType is >= SpecialType.System_SByte and <= SpecialType.System_UInt64;
        return isInteger;
    }

    private static bool IsNullableValue(IPropertySymbol property)
    {
        bool isValue = property.Name == nameof(Nullable<int>.Value)
            && property.ContainingType.OriginalDefinition.SpecialType == SpecialType.System_Nullable_T;
        return isValue;
    }

    private static bool IsFactsGetValue(IMethodSymbol method)
    {
        if (method.Name != "GetValue")
        {
            return false;
        }

        INamedTypeSymbol type = method.ContainingType;
        while (type.ContainingType is { } outer)
        {
            type = outer;
        }

        bool isFacts = TypeClassification.GetFullMetadataName(type)
            is MetadataNames.Facts
            or MetadataNames.OptionalStructFacts
            or MetadataNames.OptionalClassFacts;
        return isFacts;
    }

    private static bool IsNull(IOperation operation)
    {
        return operation.ConstantValue is { HasValue: true, Value: null };
    }

    private static bool UsesSet(IOperation operation)
    {
        return operation
            .DescendantsAndSelf()
            .Any(static part => part.Type is { } type && TypeClassification.IsFactCollection(type));
    }

    private bool UsesEarlier(IOperation operation)
    {
        return _earlier is not null && Uses(operation, _earlier);
    }

    private static bool Uses(IOperation operation, IParameterSymbol parameter)
    {
        return operation
            .DescendantsAndSelf()
            .OfType<IParameterReferenceOperation>()
            .Any(reference => SymbolEqualityComparer.Default.Equals(reference.Parameter, parameter));
    }

    private void Report(IOperation operation, string reason)
    {
        _hasError = true;
        var diagnostic = Diagnostic.Create(
            FactsDiagnostics.UnsupportedCondition,
            operation.Syntax.GetLocation(),
            operation.Syntax.ToString(),
            reason);
        _context.ReportDiagnostic(diagnostic);
    }

    /// <param name="Operation">Where it is.</param>
    /// <param name="Type">Its type, without <c>?</c>.</param>
    /// <param name="IsFileHash">Whether it is the hash of a file that is a property.</param>
    /// <param name="MayBeNull">Whether it, or an object that it is in, may be null.</param>
    private readonly record struct FactMember(IOperation Operation, ITypeSymbol Type, bool IsFileHash, bool MayBeNull);
}
