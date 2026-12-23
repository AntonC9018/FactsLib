using System.Linq.Expressions;

namespace FactsLib;

/// <summary>
/// Declares the input whose facts decide which jobs a rule has. It converts to the
/// <see cref="InputId{TInputs, TFact}" />, which reads the input in a job.
/// </summary>
[CodingRules.ConfigurationBuilder]
public sealed class AnchorBuilder<TInputs, TFact> where TInputs : notnull where TFact : notnull
{
    private readonly InputSchema _schema;

    internal AnchorBuilder(InputSchema input)
    {
        _schema = input;
    }

    /// <summary>
    /// Runs a job again only when one of these properties of its fact changes, instead of for any change. The job
    /// may read the others, but its result must not depend on them.
    /// </summary>
    /// <param name="properties">
    /// Names one property, such as <c>p => p.Path</c>, or several, such as <c>c => new { c.Type, c.Name }</c>.
    /// A member that consists of several properties, such as a key, stands for all of them.
    /// </param>
    public AnchorBuilder<TInputs, TFact> InvalidatedWhenAnyOfTheseChange<TProperties>(
        Expression<Func<TFact, TProperties>> properties)
    {
        ArgumentNullException.ThrowIfNull(properties);
        _schema.InvalidateBy(() => PropertySelection.Find(_schema, properties));
        return this;
    }

    /// <summary>Does not run a job again when its fact changes, as long as the fact exists.</summary>
    public AnchorBuilder<TInputs, TFact> InvalidatedOnlyByExistence()
    {
        _schema.InvalidateBy(static () => []);
        return this;
    }

    /// <summary>Returns the id that reads the input in a job.</summary>
    public static implicit operator InputId<TInputs, TFact>(AnchorBuilder<TInputs, TFact> anchor)
    {
        ArgumentNullException.ThrowIfNull(anchor);
        return new(anchor._schema);
    }

    /// <summary>Returns the id that reads the input in a job, for code that does not know the types.</summary>
    public static implicit operator InputId(AnchorBuilder<TInputs, TFact> anchor)
    {
        ArgumentNullException.ThrowIfNull(anchor);
        return new(anchor._schema);
    }
}

/// <summary>
/// Declares the input whose facts decide which jobs a rule without classes has. It converts to the
/// <see cref="InputId" />, which reads the input in a job.
/// </summary>
[CodingRules.ConfigurationBuilder]
public sealed class AnchorBuilder
{
    private readonly InputSchema _schema;

    internal AnchorBuilder(InputSchema input)
    {
        _schema = input;
    }

    /// <summary>
    /// Runs a job again only when one of these properties of its fact changes, instead of for any change. The job
    /// may read the others, but its result must not depend on them.
    /// </summary>
    public AnchorBuilder InvalidatedWhenAnyOfTheseChange(params ReadOnlySpan<PropertyId> properties)
    {
        if (properties.IsEmpty)
        {
            throw new ArgumentException(message: "Name at least one property.", paramName: nameof(properties));
        }
        var found = new PropertySchema[properties.Length];
        for (var i = 0; i < found.Length; i++)
        {
            found[i] = PropertySchema.Require(properties[i].Property, _schema.Kind);
        }
        _schema.InvalidateBy(() => found);
        return this;
    }

    /// <inheritdoc cref="AnchorBuilder{TInputs, TFact}.InvalidatedOnlyByExistence" />
    public AnchorBuilder InvalidatedOnlyByExistence()
    {
        _schema.InvalidateBy(static () => []);
        return this;
    }

    /// <summary>Returns the id that reads the input in a job.</summary>
    public static implicit operator InputId(AnchorBuilder anchor)
    {
        ArgumentNullException.ThrowIfNull(anchor);
        return new(anchor._schema);
    }
}
