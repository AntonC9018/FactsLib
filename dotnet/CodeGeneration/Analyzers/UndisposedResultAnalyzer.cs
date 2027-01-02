using System.Collections.Immutable;
using FactsLib.Shared;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.Diagnostics;
using Microsoft.CodeAnalysis.Operations;

namespace FactsLib.Analyzers;

/// <summary>
/// Finds results of queries and publishes, and lineages, that no code can dispose anymore, or that are kept in a local and never
/// disposed.
/// </summary>
[DiagnosticAnalyzer(LanguageNames.CSharp)]
public sealed class UndisposedResultAnalyzer : DiagnosticAnalyzer
{
    public override ImmutableArray<DiagnosticDescriptor> SupportedDiagnostics { get; } =
        ImmutableArray.Create(FactsDiagnostics.ResultNotDisposed);

    public override void Initialize(AnalysisContext context)
    {
        context.ConfigureGeneratedCodeAnalysis(GeneratedCodeAnalysisFlags.None);
        context.EnableConcurrentExecution();

        context.RegisterOperationAction(AnalyzeInvocation, OperationKind.Invocation);
    }

    private static void AnalyzeInvocation(OperationAnalysisContext context)
    {
        var invocation = (IInvocationOperation) context.Operation;
        if (invocation.TargetMethod.Name == "ConfigureAwait")
        {
            // The call that returned the task is analyzed instead.
            return;
        }

        if (IsChosenByCaller(invocation.TargetMethod.OriginalDefinition.ReturnType))
        {
            // Such a method returns what it was given, such as an item of a list, so its owner disposes it.
            return;
        }

        IOperation result = invocation;
        if (!IsResult(result.Type))
        {
            // A method of the host can return a task of a result.
            IAwaitOperation? awaited = FindAwait(invocation);
            if (awaited is null || !IsResult(awaited.Type))
            {
                return;
            }
            result = awaited;
        }

        Use use = FindUse(result);
        bool isLost = use.Local is { } local ? !IsDisposedOrPassedOn(local, invocation) : use.IsLost;
        if (isLost)
        {
            context.ReportDiagnostic(
                Diagnostic.Create(
                    FactsDiagnostics.ResultNotDisposed,
                    invocation.Syntax.GetLocation(),
                    invocation.TargetMethod.Name));
        }
    }

    /// <summary>Whether a method that returns this type, or a task of it, returns whatever type it is called with.</summary>
    private static bool IsChosenByCaller(ITypeSymbol type)
    {
        if (type is INamedTypeSymbol { TypeArguments: [var argument] } && !IsResult(type))
        {
            type = argument;
        }
        return type is ITypeParameterSymbol;
    }

    /// <summary>Returns the await of the task that the call returns, also through <c>ConfigureAwait</c>.</summary>
    private static IAwaitOperation? FindAwait(IInvocationOperation invocation)
    {
        IOperation? parent = invocation.Parent;
        if (parent is IInvocationOperation { TargetMethod.Name: "ConfigureAwait" } configured
            && configured.Instance == invocation)
        {
            parent = configured.Parent;
        }
        return parent as IAwaitOperation;
    }

    private static bool IsDisposedOrPassedOn(ILocalSymbol local, IOperation within)
    {
        IOperation root = within;
        while (root.Parent is { } parent)
        {
            root = parent;
        }
        ILookup<ISymbol, ILocalReferenceOperation> references = root.Descendants()
            .OfType<ILocalReferenceOperation>()
            .ToLookup(
                keySelector: static reference => (ISymbol) reference.Local,
                elementSelector: static reference => reference,
                comparer: SymbolEqualityComparer.Default);

        // The local and those that it is copied to.
        var found = new HashSet<ISymbol>(SymbolEqualityComparer.Default)
        {
            local,
        };
        var unread = new Queue<ISymbol>(found);
        while (unread.Count > 0)
        {
            foreach (ILocalReferenceOperation reference in references[unread.Dequeue()])
            {
                Use use = FindUse(reference);
                if (use.Local is { } copy)
                {
                    if (found.Add(copy))
                    {
                        unread.Enqueue(copy);
                    }
                }
                else if (!use.IsLost)
                {
                    return true;
                }
            }
        }
        return false;
    }

    /// <summary>Returns the local in which a pattern stores the value that it checks, or null if it only checks it.</summary>
    private static ILocalSymbol? FindDeclared(IPatternOperation pattern)
    {
        ISymbol? declared = pattern switch
        {
            IDeclarationPatternOperation declaration => declaration.DeclaredSymbol,
            IRecursivePatternOperation recursive => recursive.DeclaredSymbol,
            INegatedPatternOperation negated => FindDeclared(negated.Pattern),
            IBinaryPatternOperation both => FindDeclared(both.LeftPattern) ?? FindDeclared(both.RightPattern),
            _ => null,
        };
        return declared as ILocalSymbol;
    }

    /// <summary>Finds what happens to a result, given an expression that returns it.</summary>
    private static Use FindUse(IOperation result)
    {
        IOperation value = result;
        while (true)
        {
            switch (value.Parent)
            {
                case IConversionOperation { Type: var type } when IsAsyncEnumerable(type):
                    // It cannot be disposed through this type.
                    return Use.Lost;
                case IConversionOperation or IParenthesizedOperation or IConditionalOperation or ICoalesceOperation:
                case ISwitchExpressionArmOperation:
                case ISwitchExpressionOperation @switch when @switch.Value != value:
                    value = value.Parent;
                    continue;
                case IExpressionStatementOperation or IForEachLoopOperation:
                case IBinaryOperation or IIsTypeOperation:
                    return Use.Lost;
                case IIsPatternOperation check:
                    if (FindDeclared(check.Pattern) is { } declared)
                    {
                        return Use.StoredIn(declared);
                    }
                    return Use.Lost;
                case IConditionalAccessOperation access when access.Operation == value:
                    // In `graph?.Start`, this is what `.Start` is read from.
                    value = access.WhenNotNull
                        .DescendantsAndSelf()
                        .OfType<IConditionalAccessInstanceOperation>()
                        .First();
                    continue;
                case ISimpleAssignmentOperation assignment when assignment.Value == value:
                    if (assignment.Target is ILocalReferenceOperation target)
                    {
                        return Use.StoredIn(target.Local);
                    }
                    if (assignment.Target is IDiscardOperation)
                    {
                        return Use.Lost;
                    }
                    return Use.PassedOn;
                case ICoalesceAssignmentOperation { Target: ILocalReferenceOperation replaced } assignment
                    when assignment.Value == value:
                    return Use.StoredIn(replaced.Local);
                case ICoalesceAssignmentOperation or ISimpleAssignmentOperation when IsTarget(value):
                    // This replaces the result that the variable had.
                    return Use.Lost;
                case IVariableInitializerOperation { Parent: IVariableDeclaratorOperation declarator }:
                    if (IsUsing(declarator))
                    {
                        return Use.PassedOn;
                    }
                    return Use.StoredIn(declarator.Symbol);
                case IInvocationOperation call when call.Instance == value:
                    if (call.TargetMethod.Name is "Dispose" or "DisposeAsync")
                    {
                        return Use.PassedOn;
                    }
                    return Use.Lost;
                case IPropertyReferenceOperation property when property.Instance == value:
                    return Use.Lost;
                default:
                    return Use.PassedOn;
            }
        }
    }

    private static bool IsTarget(IOperation value) =>
        value.Parent is IAssignmentOperation assignment && assignment.Target == value;

    private static bool IsUsing(IVariableDeclaratorOperation declarator)
    {
        IOperation? parent = declarator.Parent;
        while (parent is IVariableDeclarationOperation or IVariableDeclarationGroupOperation)
        {
            parent = parent.Parent;
        }
        return parent is IUsingDeclarationOperation or IUsingOperation;
    }

    private static bool IsResult(ITypeSymbol? type)
    {
        return type is INamedTypeSymbol named
            && TypeClassification.GetFullMetadataName(named.OriginalDefinition) is
                MetadataNames.QueryResultGeneric or MetadataNames.PublishResult or MetadataNames.Lineage;
    }

    private static bool IsAsyncEnumerable(ITypeSymbol? type) => IsGeneric(type, MetadataNames.IAsyncEnumerableGeneric);

    private static bool IsGeneric(ITypeSymbol? type, string name)
    {
        return type is INamedTypeSymbol { IsGenericType: true } named
            && TypeClassification.GetFullMetadataName(named.OriginalDefinition) == name;
    }

    /// <summary>
    /// What happens to a result: nothing can dispose it anymore, a local keeps it, or other code can dispose it.
    /// </summary>
    private readonly struct Use
    {
        private Use(bool isLost, ILocalSymbol? local)
        {
            IsLost = isLost;
            Local = local;
        }

        internal static Use Lost => new(isLost: true, local: null);

        /// <summary>It is disposed, or passed to other code that can do that.</summary>
        internal static Use PassedOn => new(isLost: false, local: null);

        internal static Use StoredIn(ILocalSymbol local) => new(isLost: false, local);

        internal bool IsLost { get; }

        internal ILocalSymbol? Local { get; }
    }
}
