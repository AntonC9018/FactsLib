using System.Collections.Immutable;
using FactsLib.Shared;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.Diagnostics;
using Microsoft.CodeAnalysis.Operations;

namespace FactsLib.Analyzers;

/// <summary>
/// Finds what the engine cannot check in the conditions of lookups and queries. The library refuses the same in
/// lookups, but only when it runs, and is slow in queries, where it reads each fact to check it.
/// </summary>
[DiagnosticAnalyzer(LanguageNames.CSharp)]
public sealed class ConditionAnalyzer : DiagnosticAnalyzer
{
    public override ImmutableArray<DiagnosticDescriptor> SupportedDiagnostics { get; } =
        ImmutableArray.Create(FactsDiagnostics.UnsupportedCondition);

    public override void Initialize(AnalysisContext context)
    {
        context.ConfigureGeneratedCodeAnalysis(GeneratedCodeAnalysisFlags.None);
        context.EnableConcurrentExecution();

        context.RegisterOperationAction(AnalyzeInvocation, OperationKind.Invocation);
    }

    private static void AnalyzeInvocation(OperationAnalysisContext context)
    {
        var invocation = (IInvocationOperation) context.Operation;
        if (FindForm(invocation.TargetMethod) is not { } form)
        {
            return;
        }

        foreach (IArgumentOperation argument in invocation.Arguments)
        {
            // A condition that is not written here is only checked at run time.
            if (IsCondition(argument.Parameter) && FindLambda(argument.Value) is { } lambda)
            {
                new ConditionChecker(context, form, lambda).Check();
            }
        }
    }

    private static ConditionForm? FindForm(IMethodSymbol method)
    {
        if (method.ContainingType is not { } type)
        {
            return null;
        }

        return TypeClassification.GetFullMetadataName(type.OriginalDefinition) switch
        {
            MetadataNames.LookupBuilderGeneric => ConditionForm.Where,
            MetadataNames.SetLookupBuilderGeneric when method.Name == "Match" => ConditionForm.Match,
            MetadataNames.SetLookupBuilderGeneric => ConditionForm.Where,
            MetadataNames.FilterExtensions when IsRule(method.Parameters[0].Type) => ConditionForm.Jobs,
            MetadataNames.FilterExtensions => ConditionForm.Facts,
            _ => null,
        };
    }

    private static bool IsRule(ITypeSymbol type)
    {
        return TypeClassification.GetFullMetadataName(type.OriginalDefinition) == MetadataNames.RuleGeneric;
    }

    /// <summary>Whether a parameter is a lambda that returns whether a fact matches.</summary>
    private static bool IsCondition(IParameterSymbol? parameter)
    {
        if (parameter?.OriginalDefinition.Type is not INamedTypeSymbol { Name: "Expression" } expression)
        {
            return false;
        }

        bool returnsBoolean = expression.TypeArguments
            is [INamedTypeSymbol { TypeArguments: [.., { SpecialType: SpecialType.System_Boolean }] }];
        return returnsBoolean;
    }

    private static IAnonymousFunctionOperation? FindLambda(IOperation value)
    {
        IOperation current = value;
        while (current is IConversionOperation conversion)
        {
            current = conversion.Operand;
        }

        if (current is IDelegateCreationOperation creation)
        {
            current = creation.Target;
        }

        return current as IAnonymousFunctionOperation;
    }
}

internal enum ConditionForm
{
    /// <summary>The condition of a lookup, whose first parameter is all earlier inputs.</summary>
    Where,

    /// <summary>The condition of a match, whose first parameter is a fact of an earlier set.</summary>
    Match,

    /// <summary>A filter of facts, whose only parameter is the fact.</summary>
    Facts,

    /// <summary>A filter of jobs, whose only parameter is all inputs.</summary>
    Jobs,
}
