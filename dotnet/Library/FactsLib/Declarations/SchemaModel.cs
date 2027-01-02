using FactsLib.Native;

namespace FactsLib;

internal sealed class SchemaModel
{
    private readonly List<KindSchema> _kinds = [];
    private readonly Dictionary<string, KindSchema> _kindsByName = new(StringComparer.Ordinal);
    private readonly Dictionary<Type, KindSchema> _kindsByType = [];
    private readonly List<RuleSchema> _rules = [];
    private readonly Dictionary<string, RuleSchema> _rulesByName = new(StringComparer.Ordinal);
    private readonly Lock _finalizeGate = new();
    private volatile bool _frozen;
    private bool _finalized;

    internal DeclaredFolders<InputFolder> InputFolders { get; } =
        new("Input folder", static (name, index) => new InputFolder(name, index));

    internal DeclaredFolders<OutputFolder> OutputFolders { get; } =
        new("Output folder", static (name, index) => new OutputFolder(name, index));

    internal IReadOnlyList<KindSchema> Kinds => _kinds;
    internal IReadOnlyList<RuleSchema> Rules => _rules;
    internal KindSchema? PartitionKey { get; private set; }

    internal void Freeze() => _frozen = true;

    internal void ThrowIfFrozen()
    {
        if (_frozen)
        {
            throw new InvalidOperationException("Cannot modify declarations after Open has been called.");
        }
    }

    internal InputFolder GetInputFolder(string name)
    {
        if (InputFolders.Find(name) is { } folder)
        {
            return folder;
        }
        var message = $"Unknown input folder '{name}'.";
        throw new EngineBugException(message);
    }

    internal KindSchema SetPartitionKey(Type? clrType, object? shape)
    {
        ThrowIfFrozen();
        var pk = new KindSchema(
            ownerSchema: this,
            nativeId: NativeMethods.PartitionKeyKind,
            name: "<partition_key>",
            clrType: clrType,
            shape: shape,
            isPartitionKey: true);
        PartitionKey = pk;
        return pk;
    }

    /// <summary>Finds a kind declared from generated code. A kind declared by hand with this name is an error.</summary>
    internal KindSchema? FindGeneratedKind(string name, object shape)
    {
        if (!_kindsByName.TryGetValue(name, out var existing))
        {
            return null;
        }
        if (existing.Shape != shape)
        {
            var message = $"Fact kind '{name}' is already declared by hand or for another type.";
            throw new InvalidOperationException(message);
        }
        return existing;
    }

    internal KindSchema AddKind(string name, Type? clrType, object? shape)
    {
        ThrowIfFrozen();
        if (_kindsByName.ContainsKey(name))
        {
            var message = $"Fact kind '{name}' is already declared.";
            throw new InvalidOperationException(message);
        }
        if (clrType is not null && _kindsByType.ContainsKey(clrType))
        {
            var message = $"Type '{clrType.FullName}' is already declared as a fact kind.";
            throw new InvalidOperationException(message);
        }
        var kind = new KindSchema(
            ownerSchema: this,
            nativeId: new NativeKindId((uint) _kinds.Count),
            name: name,
            clrType: clrType,
            shape: shape,
            isPartitionKey: false);
        _kinds.Add(kind);
        _kindsByName.Add(name, kind);
        if (clrType is not null)
        {
            _kindsByType.Add(clrType, kind);
        }
        return kind;
    }

    internal bool TryGetKindByType(Type type, out KindSchema kind) =>
        _kindsByType.TryGetValue(type, out kind!);

    internal KindSchema RequireKindByType(Type? type)
    {
        if (type is null || !TryGetKindByType(type, out var kind))
        {
            var message = $"Type '{type?.FullName}' is not a declared fact kind on this engine.";
            throw new ArgumentException(message);
        }
        return kind;
    }

    internal KindSchema RequireOwned(FactKind kind, string? paramName = null)
    {
        var schema = kind.RequireSchema();
        EnsureKindOwned(schema, paramName);
        return schema;
    }

    internal void EnsureKindOwned(KindSchema kind, string? paramName = null)
    {
        if (!ReferenceEquals(objA: kind.OwnerSchema, objB: this))
        {
            var message = $"Fact kind '{kind.Name}' does not belong to this engine.";
            throw new ArgumentException(message: message, paramName: paramName);
        }
    }

    /// <param name="name">The saved name of the rule.</param>
    /// <param name="version">The version of the host's code.</param>
    /// <param name="outputs">The kinds that the jobs of the rule output.</param>
    /// <param name="requiredInputs">The names of the inputs that must be declared before the engine opens.</param>
    internal RuleSchema AddRule(
        string name,
        int version,
        IReadOnlyList<RuleOutput> outputs,
        IReadOnlyList<string> requiredInputs)
    {
        ThrowIfFrozen();
        ArgumentException.ThrowIfNullOrEmpty(name);
        ArgumentOutOfRangeException.ThrowIfNegativeOrZero(version);
        if (_rulesByName.ContainsKey(name))
        {
            var message = $"Rule '{name}' is already declared.";
            throw new InvalidOperationException(message);
        }
        var nativeId = new NativeRuleId((uint) _rules.Count);
        var implementationVersion = new ImplementationVersion(version);
        var rule = new RuleSchema(
            this,
            nativeId,
            name,
            implementationVersion,
            outputs,
            requiredInputs);
        _rules.Add(rule);
        _rulesByName.Add(name, rule);
        return rule;
    }

    internal RuleSchema GetRule(NativeRuleId rule) => _rules[checked((int) rule.Number)];

    internal void EnsureRuleOwned(RuleSchema rule, string paramName)
    {
        if (!ReferenceEquals(objA: rule.OwnerSchema, objB: this))
        {
            var message = $"Rule '{rule.Name}' does not belong to this engine.";
            throw new ArgumentException(message: message, paramName: paramName);
        }
    }

    internal void FinalizeAndValidate()
    {
        lock (_finalizeGate)
        {
            if (_finalized)
            {
                return;
            }
            foreach (var kind in _kinds)
            {
                kind.FinalizeAndValidate();
            }
            foreach (var rule in _rules)
            {
                rule.Validate();
            }
            _finalized = true;
        }
    }
}
