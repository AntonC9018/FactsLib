using System.Linq.Expressions;

namespace FactsLib;

/// <summary>Creates filters that compare properties, to keep and use in many queries.</summary>
public static class FilterByExtensions
{
    extension<TFact>(FactKind<TFact> kind) where TFact : notnull
    {
        /// <summary>Creates a filter for the facts that have the value that a query gives.</summary>
        /// <param name="property">The property to compare.</param>
        public ParsedFilter<TFact, T> FilterBy<T>(Expression<Func<TFact, T>> property)
        {
            kind.RequireSchema();
            var shape = FilterParser<T>.ParseProperties(anchor: null, property);
            return new ParsedFilter<TFact, T>(shape);
        }

        /// <summary>Creates a filter for the facts that have the values that a query gives.</summary>
        /// <param name="first">The first property to compare.</param>
        /// <param name="second">The second property to compare.</param>
        public ParsedFilter<TFact, T1, T2> FilterBy<T1, T2>(
            Expression<Func<TFact, T1>> first,
            Expression<Func<TFact, T2>> second)
        {
            kind.RequireSchema();
            var shape = FilterParser<ValueTuple<T1, T2>>.ParseProperties(anchor: null, first, second);
            return new ParsedFilter<TFact, T1, T2>(shape);
        }

        /// <summary>Creates a filter for the facts that have the values that a query gives.</summary>
        /// <param name="first">The first property to compare.</param>
        /// <param name="second">The second property to compare.</param>
        /// <param name="third">The third property to compare.</param>
        public ParsedFilter<TFact, T1, T2, T3> FilterBy<T1, T2, T3>(
            Expression<Func<TFact, T1>> first,
            Expression<Func<TFact, T2>> second,
            Expression<Func<TFact, T3>> third)
        {
            kind.RequireSchema();
            var shape = FilterParser<ValueTuple<T1, T2, T3>>.ParseProperties(anchor: null, first, second, third);
            return new ParsedFilter<TFact, T1, T2, T3>(shape);
        }
    }

    extension<TInputs, TOutput>(Rule<TInputs, TOutput> rule) where TInputs : notnull
    {
        /// <summary>Creates a filter for the jobs whose anchor has the value that a query gives.</summary>
        /// <param name="property">A property of the key of the anchor.</param>
        public ParsedFilter<TInputs, T> FilterBy<T>(Expression<Func<TInputs, T>> property)
        {
            var anchor = rule.Schema.RequireAnchor();
            var shape = FilterParser<T>.ParseProperties(anchor, property);
            return new ParsedFilter<TInputs, T>(shape);
        }

        /// <summary>Creates a filter for the jobs whose anchor has the values that a query gives.</summary>
        /// <param name="first">The first property to compare.</param>
        /// <param name="second">The second property to compare.</param>
        public ParsedFilter<TInputs, T1, T2> FilterBy<T1, T2>(
            Expression<Func<TInputs, T1>> first,
            Expression<Func<TInputs, T2>> second)
        {
            var anchor = rule.Schema.RequireAnchor();
            var shape = FilterParser<ValueTuple<T1, T2>>.ParseProperties(anchor, first, second);
            return new ParsedFilter<TInputs, T1, T2>(shape);
        }

        /// <summary>Creates a filter for the jobs whose anchor has the values that a query gives.</summary>
        /// <param name="first">The first property to compare.</param>
        /// <param name="second">The second property to compare.</param>
        /// <param name="third">The third property to compare.</param>
        public ParsedFilter<TInputs, T1, T2, T3> FilterBy<T1, T2, T3>(
            Expression<Func<TInputs, T1>> first,
            Expression<Func<TInputs, T2>> second,
            Expression<Func<TInputs, T3>> third)
        {
            var anchor = rule.Schema.RequireAnchor();
            var shape = FilterParser<ValueTuple<T1, T2, T3>>.ParseProperties(anchor, first, second, third);
            return new ParsedFilter<TInputs, T1, T2, T3>(shape);
        }
    }
}
