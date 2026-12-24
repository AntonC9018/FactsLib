using System.Globalization;
using System.Text;

namespace FactsLib;

/// <summary>Names a job by its rule and its anchor fact, and prints as <c>title(ivanov.pdf)</c>.</summary>
public readonly struct JobReference
{
    private readonly IRule? _rule;

    internal JobReference(IRule rule, Accessor? key)
    {
        _rule = rule;
        Key = key;
    }

    /// <summary>The rule of the job, which is the object that was declared.</summary>
    public IRule Rule => _rule ?? throw new InvalidOperationException("The JobReference is not initialized.");

    /// <summary>
    /// The anchor fact of the job, or null if the rule has no anchor. Only its key can be read, until the query
    /// result or the engine is disposed.
    /// </summary>
    public Accessor? Key { get; }

    /// <inheritdoc />
    public override string ToString()
    {
        if (Key is not { } key)
        {
            return Rule.Name;
        }
        var row = key.RequireAlive();
        var text = new StringBuilder(Rule.Name);
        text.Append('(');
        var separator = string.Empty;
        foreach (var property in row.Kind.KeyProperties)
        {
            var value = row.ReadBoxed(property, property.Codec);
            text.Append(separator)
                .Append(CultureInfo.InvariantCulture, $"{value}");
            separator = ", ";
        }
        text.Append(')');
        return text.ToString();
    }
}
