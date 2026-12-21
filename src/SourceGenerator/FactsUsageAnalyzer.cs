using System.Collections.Immutable;
using FactsLib.Shared;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.Diagnostics;
using Microsoft.CodeAnalysis.Operations;

namespace FactsLib.SourceGenerator;

[DiagnosticAnalyzer(LanguageNames.CSharp)]
public sealed class FactsUsageAnalyzer : DiagnosticAnalyzer
{
    public override ImmutableArray<DiagnosticDescriptor> SupportedDiagnostics { get; } =
        ImmutableArray.Create(
            FactsDiagnostics.CollectionPassedToRecord,
            FactsDiagnostics.UntypedFactWithoutKind,
            FactsDiagnostics.AccessorPassedAsFact,
            FactsDiagnostics.FactKeyPassedAsFact,
            FactsDiagnostics.NotAFactKind,
            FactsDiagnostics.MissingFactKey,
            FactsDiagnostics.OptionalFactKey,
            FactsDiagnostics.UnsupportedPropertyType,
            FactsDiagnostics.FileContentFactKey,
            FactsDiagnostics.InvalidFactKind,
            FactsDiagnostics.NoAccessibleConstructor);

    public override void Initialize(AnalysisContext context)
    {
        context.ConfigureGeneratedCodeAnalysis(GeneratedCodeAnalysisFlags.None);
        context.EnableConcurrentExecution();

        context.RegisterOperationAction(AnalyzeInvocation, OperationKind.Invocation);
        context.RegisterSymbolAction(AnalyzeNamedType, SymbolKind.NamedType);
    }

    private static void AnalyzeNamedType(SymbolAnalysisContext context)
    {
        if (context.Symbol is not INamedTypeSymbol type)
        {
            return;
        }

        if (!TypeClassification.HasAttribute(type, MetadataNames.FactKindAttribute))
        {
            return;
        }

        FactKindAnalysisResult result = FactTypeAnalyzer.AnalyzeFactKind(type);
        foreach (Diagnostic diagnostic in result.Diagnostics)
        {
            context.ReportDiagnostic(diagnostic);
        }
    }

    private static void AnalyzeInvocation(OperationAnalysisContext context)
    {
        if (context.Operation is not IInvocationOperation invocation)
        {
            return;
        }

        IMethodSymbol method = invocation.TargetMethod;
        if (method.Name is not ("Record" or "RecordRange" or "Rescan"))
        {
            return;
        }

        if (!method.IsGenericMethod || method.TypeArguments.Length != 1)
        {
            return;
        }

        bool isChangeSet = method.ContainingType is not null
            && TypeClassification.GetFullMetadataName(method.ContainingType) == MetadataNames.ChangeSet;
        if (!isChangeSet)
        {
            return;
        }

        // Skip overloads that take Fact<TFact>, IEnumerable<Fact<TFact>>, or ReadOnlySpan<Fact<TFact>>.
        if (method.Parameters.Length == 0 || IsFactWrapperParameter(method.Parameters[0].Type))
        {
            return;
        }

        ITypeSymbol factType = method.TypeArguments[0];
        if (factType is ITypeParameterSymbol or IErrorTypeSymbol)
        {
            return;
        }

        Location location = invocation.Arguments.Length > 0
            ? invocation.Arguments[0].Syntax.GetLocation()
            : invocation.Syntax.GetLocation();

        string displayName = TypeClassification.GetShortTypeName(factType);
        ITypeSymbol underlying = TypeClassification.UnwrapNullableType(factType).Underlying;

        if (TypeClassification.IsUntypedFact(underlying))
        {
            if (method.Name is "Rescan" or "RecordRange")
            {
                context.ReportDiagnostic(Diagnostic.Create(
                    FactsDiagnostics.UntypedFactWithoutKind,
                    location,
                    method.Name));
            }

            return;
        }

        if (TypeClassification.IsAccessorType(underlying))
        {
            context.ReportDiagnostic(Diagnostic.Create(
                FactsDiagnostics.AccessorPassedAsFact,
                location,
                displayName));
            return;
        }

        if (TypeClassification.ImplementsIFactKey(underlying))
        {
            context.ReportDiagnostic(Diagnostic.Create(
                FactsDiagnostics.FactKeyPassedAsFact,
                location,
                displayName));
            return;
        }

        if (TypeClassification.IsCollectionType(underlying))
        {
            DiagnosticDescriptor descriptor = method.Name == "Record"
                ? FactsDiagnostics.CollectionPassedToRecord
                : FactsDiagnostics.NotAFactKind;
            context.ReportDiagnostic(Diagnostic.Create(
                descriptor,
                location,
                displayName));
            return;
        }

        if (TypeClassification.IsKnownNonFactType(underlying))
        {
            context.ReportDiagnostic(Diagnostic.Create(
                FactsDiagnostics.NotAFactKind,
                location,
                displayName));
        }
    }

    private static bool IsFactWrapperParameter(ITypeSymbol parameterType)
    {
        if (TypeClassification.IsTypedFact(parameterType))
        {
            return true;
        }

        if (parameterType is INamedTypeSymbol { TypeArguments.Length: 1 } named)
        {
            string origName = TypeClassification.GetFullMetadataName(named.OriginalDefinition);
            if (origName is MetadataNames.IEnumerableGeneric or MetadataNames.ReadOnlySpan
                && TypeClassification.IsTypedFact(named.TypeArguments[0]))
            {
                return true;
            }
        }

        return false;
    }
}
