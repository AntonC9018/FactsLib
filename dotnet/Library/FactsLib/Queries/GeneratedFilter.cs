using System.ComponentModel;
using FactsLib.Generated;
using FactsLib.Native;

namespace FactsLib
{
    /// <summary>
    /// A filter that was generated from a method with <see cref="FilterAttribute" />, with the values it compares.
    /// </summary>
    public readonly struct Filter<TFact, TValues> where TFact : notnull
    {
        private readonly TValues _values;
        private readonly FilterShape<TValues>? _shape;

        internal Filter(TValues values, FilterShape<TValues> shape)
        {
            _values = values;
            _shape = shape;
        }

        /// <summary>Turns a filter of the jobs of a rule into one of the facts that they belong to.</summary>
        internal Filter<TAnchor, TValues> ForAnchor<TAnchor>() where TAnchor : notnull
        {
            if (_shape is null)
            {
                throw new ArgumentException(message: "Filter is not initialized.", paramName: "filter");
            }
            return new Filter<TAnchor, TValues>(_values, _shape);
        }

        internal FilterNode ToNode()
        {
            if (_shape is null)
            {
                throw new ArgumentException(message: "Filter is not initialized.", paramName: "filter");
            }
            return new GeneratedFilterNode<TValues>(_values, _shape);
        }
    }
}

namespace FactsLib.Generated
{
    /// <summary>Used only by generated code.</summary>
    [EditorBrowsable(EditorBrowsableState.Never)]
    public abstract class FilterShape<TValues>
    {
        /// <summary>Whether the filter can be checked with only the key of a fact.</summary>
        public abstract bool UsesOnlyKey { get; }

        /// <summary>Writes the conditions, each after those that it joins.</summary>
        public abstract void Write(TValues values, FilterWriter target);

        /// <summary>Creates the filter for some values.</summary>
        public Filter<TFact, TValues> NewFilter<TFact>(TValues values) where TFact : notnull => new(values, this);
    }

    /// <summary>Used only by generated code.</summary>
    [EditorBrowsable(EditorBrowsableState.Never)]
    [CodingRules.ConfigurationBuilder]
    public readonly ref struct FilterWriter
    {
        private readonly nint _filter;
        private readonly KindSchema _kind;

        internal FilterWriter(nint filter, KindSchema kind)
        {
            _filter = filter;
            _kind = kind;
        }

        /// <summary>Adds a comparison of a property with a value, or with nothing if it is null.</summary>
        public void EqualTo<T>(string property, T? value) where T : struct
        {
            if (value is not { } present)
            {
                IsMissing(property);
                return;
            }
            Write(property, present);
        }

        /// <inheritdoc cref="EqualTo{T}(string, T?)" />
        public void EqualTo<T>(string property, T? value)
        {
            if (value is null)
            {
                IsMissing(property);
                return;
            }
            Write(property, value);
        }

        /// <summary>Adds whether an optional property has no value.</summary>
        public void IsMissing(string property)
        {
            var id = Find(property);
            NativeCall.ThrowIfError(NativeMethods.FilterMissing(_filter, id, out var error), in error);
        }

        /// <summary>Joins the last two conditions.</summary>
        public void And()
        {
            NativeCall.ThrowIfError(NativeMethods.FilterAnd(_filter, out var error), in error);
        }

        /// <summary>Joins the last two conditions, of which one is enough.</summary>
        public void Or()
        {
            NativeCall.ThrowIfError(NativeMethods.FilterOr(_filter, out var error), in error);
        }

        /// <summary>Negates the last condition.</summary>
        public void Not()
        {
            NativeCall.ThrowIfError(NativeMethods.FilterNot(_filter, out var error), in error);
        }

        private void Write<T>(string property, T value)
        {
            var id = Find(property);
            PropertyCodec<T>.Required.Write(PropertySink.ForFilter(_filter, id), value);
        }

        private NativePropertyId Find(string property)
        {
            if (_kind.TryGetProperty(property, out var schema))
            {
                return schema.NativeId;
            }
            var message = $"The filter uses the property '{property}', which '{_kind.Name}' was declared without.";
            throw new InvalidOperationException(message);
        }
    }
}
