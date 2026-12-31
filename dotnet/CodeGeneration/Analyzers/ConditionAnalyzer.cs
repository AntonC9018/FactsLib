using System.Collections.Immutable;
using FactsLib.Shared;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.Diagnostics;
using Microsoft.CodeAnalysis.Operations;

namespace FactsLib.Analyzers;

/// <summary>
/// Finds what the engine cannot check in the conditions of lookups and queries, and in methods that are filters. The
/// library refuses the same in lookups, but only when it runs, and is slow in queries, where it reads each fact to
/// check it.
/// </summary>
[DiagnosticAnalyzer(LanguageNames.CSharp)]
public sealed class ConditionAnalyzer : DiagnosticAnalyzer
{
    public override ImmutableArray<DiagnosticDescriptor> SupportedDiagnostics { get; } =
        ImmutableArray.Create(
            item1: FactsDiagnostics.UnsupportedCondition,
            item2: FactsDiagnostics.InvalidFilterMethod);

    public override void Initialize(AnalysisContext context)
    {
        context.ConfigureGeneratedCodeAnalysis(GeneratedCodeAnalysisFlags.None);
        context.EnableConcurrentExecution();

        context.RegisterOperationAction(AnalyzeInvocation, OperationKind.Invocation);
        context.RegisterOperationAction(AnalyzeFilterMethod, OperationKind.MethodBody);
    }

    private static void AnalyzeFilterMethod(OperationAnalysisContext context)
    {
        if (context.ContainingSymbol is IMethodSymbol method
            && TypeClassification.HasAttribute(method, MetadataNames.FilterAttribute))
        {
            FilterMethodReader.Read(
                method,
                (IMethodBodyOperation) context.Operation,
                context.Compilation,
                context.ReportDiagnostic);
        }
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
                CheckLambda(context, form, lambda);
            }
        }
    }

    private static void CheckLambda(
        OperationAnalysisContext context,
        ConditionForm form,
        IAnonymousFunctionOperation lambda)
    {
        if (lambda.Body.Operations is not [IReturnOperation { ReturnedValue: { } body }])
        {
            return;
        }

        ImmutableArray<IParameterSymbol> parameters = lambda.Symbol.Parameters;
        bool isQuery = form == ConditionForm.Query;
        IParameterSymbol? earlier = isQuery ? null : parameters[0];
        IParameterSymbol fact = isQuery ? parameters[0] : parameters[parameters.Length - 1];
        var checker = new ConditionChecker(
            context.Compilation,
            context.ReportDiagnostic,
            form,
            fact: fact,
            earlier: earlier);
        checker.Check(body);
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
            MetadataNames.Partition or MetadataNames.Filter => ConditionForm.Query,
            MetadataNames.FactKindGeneric or MetadataNames.RuleGeneric => ConditionForm.Query,
            _ => null,
        };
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
