using System.Collections.Immutable;
using System.Text;
using FactsLib.Shared;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;
using Microsoft.CodeAnalysis.Operations;
using Microsoft.CodeAnalysis.Text;
using SourceGeneration.Helpers;
using SourceGeneration.Models;

namespace FactsLib.SourceGenerator;

/// <summary>Adds an overload that returns the filter to each method with the attribute Filter.</summary>
[Generator(LanguageNames.CSharp)]
public sealed class FilterGenerator : IIncrementalGenerator
{
    private readonly record struct NumberedFilter(FilterMethodModel Filter, int Number);

    private readonly record struct FilterName(TypeDeclarationPath ContainingType, string Name);

    public void Initialize(IncrementalGeneratorInitializationContext context)
    {
        IncrementalValuesProvider<FilterMethodModel?> filters = context.SyntaxProvider
            .ForAttributeWithMetadataName(
                MetadataNames.FilterAttribute,
                predicate: static (node, _) => node is MethodDeclarationSyntax,
                transform: Read)
            .Where(static filter => filter is not null);

        // Those of the same name must get different classes.
        IncrementalValuesProvider<NumberedFilter> numbered = filters
            .Collect()
            .SelectMany(static (all, _) => Number(all));

        context.RegisterSourceOutput(numbered, static (spc, item) =>
        {
            string shapeName = $"__{item.Filter.Name.TrimStart('@')}Filter{item.Number}";
            MemberDeclarationSyntax[] members =
            [
                SyntaxFactory.ParseMemberDeclaration(WriteOverload(item.Filter, shapeName))!,
                SyntaxFactory.ParseMemberDeclaration(WriteShape(item.Filter, shapeName))!,
            ];
            SourceText source = item.Filter.ContainingType
                .ToCompilationUnit(members)
                .GetText(Encoding.UTF8);
            string fileName = $"{item.Filter.ContainingType.HintName}.{shapeName}.g.cs";
            spc.AddSource(hintName: fileName, sourceText: source);
        });
    }

    private static FilterMethodModel? Read(GeneratorAttributeSyntaxContext context, CancellationToken ct)
    {
        if (context.SemanticModel.GetOperation(context.TargetNode, ct) is not IMethodBodyOperation body)
        {
            return null;
        }

        // The analyzer reports what is wrong.
        var method = (IMethodSymbol) context.TargetSymbol;
        FilterMethodModel? filter = FilterMethodReader.Read(
            method,
            body,
            context.SemanticModel.Compilation,
            report: static _ => { });
        return filter;
    }

    private static IEnumerable<NumberedFilter> Number(ImmutableArray<FilterMethodModel?> all)
    {
        var counts = new Dictionary<FilterName, int>();
        foreach (FilterMethodModel? filter in all.OrderBy(static f => f!.ParameterTypes, StringComparer.Ordinal))
        {
            var key = new FilterName(filter!.ContainingType, filter.Name);
            counts.TryGetValue(key, out int count);
            counts[key] = count + 1;
            yield return new NumberedFilter(filter, Number: count + 1);
        }
    }

    private static string GetValuesType(FilterMethodModel filter)
    {
        ImmutableArray<FilterValueModel> values = filter.Values.AsImmutableArray();
        return values switch
        {
            [] => "global::System.ValueTuple",
            [var single] => single.Type,
            _ => $"({string.Join(", ", values.Select(static value => value.Type))})",
        };
    }

    private static string WriteOverload(FilterMethodModel filter, string shapeName)
    {
        ImmutableArray<FilterValueModel> values = filter.Values.AsImmutableArray();
        string argument = values switch
        {
            [] => "default",
            [var single] => single.Expression,
            _ => $"({string.Join(", ", values.Select(static value => value.Expression))})",
        };
        return $"""
            {filter.Accessibility} static global::FactsLib.Filter<{filter.FactType}, {GetValuesType(filter)}> {filter.Name}({filter.Parameters}) =>
                {shapeName}.Instance.NewFilter<{filter.FactType}>({argument});

            """;
    }

    private static string WriteShape(FilterMethodModel filter, string shapeName)
    {
        string valuesType = GetValuesType(filter);
        using var writer = new IndentedTextWriter();
        writer.WriteLine($"private sealed class {shapeName} : global::FactsLib.Generated.FilterShape<{valuesType}>");
        using (writer.WriteBlock())
        {
            writer.WriteLine($"public static readonly {shapeName} Instance = new();");
            writer.WriteLine();
            string usesOnlyKey = filter.UsesOnlyKey ? "true" : "false";
            writer.WriteLine($"public override bool UsesOnlyKey => {usesOnlyKey};");
            writer.WriteLine();
            writer.WriteLine($"public override void Write({valuesType} values, global::FactsLib.Generated.FilterWriter target)");
            using (writer.WriteBlock())
            {
                foreach (FilterStepModel step in filter.Steps)
                {
                    writer.WriteLine($"target.{step.Kind}({WriteArguments(step, filter.Values.Length)});");
                }
            }
        }

        return writer.ToString();
    }

    private static string WriteArguments(FilterStepModel step, int valueCount)
    {
        if (step.Property is null)
        {
            return string.Empty;
        }

        if (step.Kind == FilterStepKind.IsMissing)
        {
            return $"\"{step.Property}\"";
        }

        string value = valueCount == 1 ? "values" : $"values.Item{step.ValueIndex + 1}";
        return $"\"{step.Property}\", {value}";
    }
}
