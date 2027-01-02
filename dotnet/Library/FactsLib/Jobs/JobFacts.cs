using FactsLib.Native;

namespace FactsLib;

/// <summary>The facts that a page of jobs or attempts refers to.</summary>
internal sealed class JobFacts(NativeData data, SchemaModel schema)
{
    private readonly RowSets _rowSets = new(data, schema);

    internal string GetInputName(NativeInputId input)
    {
        return schema.GetRule(input.Rule)
            .GetInput(input)
            .Name;
    }

    /// <summary>Returns a fact of which only the key can be read.</summary>
    internal RowLocation GetKey(NativeRow row) => _rowSets.GetKey(row);

    /// <summary>Returns the key of the anchor fact of a job, or null if its rule has no anchor.</summary>
    internal RowLocation? FindAnchor(in NativeJobReference job) => job.HasKey ? GetKey(job.Key) : null;

    internal JobReference GetJob(in NativeJobReference job) => _rowSets.GetJob(in job);

    /// <summary>Returns the inputs of a job, of which only the key of the anchor can be read.</summary>
    internal JobInputs GetInputs(in NativeJobReference job)
    {
        var rule = schema.GetRule(job.Rule);
        var anchor = FindAnchor(in job);
        return new AnchorInputs(rule, anchor);
    }

    internal InputChange GetChange(in NativeInputChange change)
    {
        Accessor? before = change.HasBefore ? GetFact(change.Before) : null;
        Accessor? after = change.HasAfter ? GetFact(change.After) : null;
        return new InputChange(GetInputName(change.Input), before: before, after: after);
    }

    private Accessor GetFact(NativeRow row)
    {
        return _rowSets.GetFact(row)
            .ToFact();
    }
}

/// <summary>The inputs of a job that is not in a chunk, so that only its anchor is known.</summary>
internal sealed class AnchorInputs(RuleSchema rule, RowLocation? anchor) : JobInputs
{
    internal override InputSchema RequireInput(string name) => rule.RequireInput(name);

    internal override RowLocation? FindInputRow(InputSchema input)
    {
        if (!ReferenceEquals(objA: input, objB: rule.FindAnchor()))
        {
            throw NotKnown(input);
        }
        return anchor;
    }

    internal override InputRows GetInputRows(InputSchema input) => throw NotKnown(input);

    private InvalidOperationException NotKnown(InputSchema input)
    {
        var message = $"Input '{input.Name}' cannot be read here, because a job outside a chunk has only the key of its anchor.";
        return new InvalidOperationException(message);
    }
}
