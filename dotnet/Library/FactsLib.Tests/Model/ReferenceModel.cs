using System.Diagnostics.CodeAnalysis;

namespace FactsLib.Tests.Model;

internal sealed record ModelPropertySpec(
    string Name,
    Type ClrType,
    PropertyFlags Flags,
    bool IsOptional)
{
    internal bool IsKey => (Flags & PropertyFlags.Key) != 0;
}

internal sealed class ModelKindSpec
{
    private readonly Dictionary<string, ModelPropertySpec> _byName = new(StringComparer.Ordinal);
    private readonly List<ModelPropertySpec> _keyProperties = [];

    internal ModelKindSpec(string name, IReadOnlyList<ModelPropertySpec> properties)
    {
        ArgumentException.ThrowIfNullOrEmpty(name);
        ArgumentNullException.ThrowIfNull(properties);
        Name = name;
        Properties = [.. properties];
        foreach (var prop in Properties)
        {
            if (!_byName.TryAdd(prop.Name, prop))
            {
                var message = $"Duplicate property '{prop.Name}' on kind '{name}'.";
                throw new ArgumentException(message);
            }
            if (prop.IsKey)
            {
                if (prop.IsOptional)
                {
                    var message = $"Key property '{prop.Name}' on kind '{name}' cannot be optional.";
                    throw new ArgumentException(message);
                }
                _keyProperties.Add(prop);
            }
        }
        if (_keyProperties.Count == 0)
        {
            var message = $"Kind '{name}' must declare at least one key property.";
            throw new ArgumentException(message);
        }
    }

    internal string Name { get; }
    internal IReadOnlyList<ModelPropertySpec> Properties { get; }
    internal IReadOnlyList<ModelPropertySpec> KeyProperties => _keyProperties;

    internal bool TryGetProperty(string name, [NotNullWhen(true)] out ModelPropertySpec? property) =>
        _byName.TryGetValue(name, out property);
}

internal sealed class ModelSchema
{
    private readonly HashSet<string> _inputFolderSet = new(StringComparer.Ordinal);
    private readonly Dictionary<string, ModelKindSpec> _kindsByName = new(StringComparer.Ordinal);

    internal ModelSchema(
        IReadOnlyList<string> inputFolders,
        IReadOnlyList<ModelPropertySpec> partitionKeyProperties,
        IReadOnlyList<ModelKindSpec> kinds)
    {
        ArgumentNullException.ThrowIfNull(inputFolders);
        ArgumentNullException.ThrowIfNull(partitionKeyProperties);
        ArgumentNullException.ThrowIfNull(kinds);

        InputFolders = [.. inputFolders];
        foreach (var folder in InputFolders)
        {
            if (!_inputFolderSet.Add(folder))
            {
                var message = $"Duplicate input folder '{folder}'.";
                throw new ArgumentException(message);
            }
        }

        PartitionKeyProperties = [.. partitionKeyProperties];
        if (PartitionKeyProperties.Count == 0)
        {
            throw new ArgumentException("Partition key must declare at least one property.");
        }

        Kinds = [.. kinds];
        foreach (var kind in Kinds)
        {
            if (!_kindsByName.TryAdd(kind.Name, kind))
            {
                var message = $"Duplicate kind '{kind.Name}'.";
                throw new ArgumentException(message);
            }
        }
    }

    internal IReadOnlyList<string> InputFolders { get; }
    internal IReadOnlyList<ModelPropertySpec> PartitionKeyProperties { get; }
    internal IReadOnlyList<ModelKindSpec> Kinds { get; }

    internal bool HasInputFolder(string name) => _inputFolderSet.Contains(name);

    internal ModelKindSpec RequireKind(string name)
    {
        if (!_kindsByName.TryGetValue(name, out var kind))
        {
            var message = $"Unknown kind '{name}'.";
            throw new ArgumentException(message);
        }
        return kind;
    }
}

internal sealed class ModelFactKey : IEquatable<ModelFactKey>
{
    private readonly object[] _values;

    internal ModelFactKey(object[] values)
    {
        _values = values;
    }

    internal IReadOnlyList<object> Values => _values;

    public bool Equals(ModelFactKey? other)
    {
        if (other is null || _values.Length != other._values.Length)
        {
            return false;
        }
        for (var i = 0; i < _values.Length; i++)
        {
            if (!ModelValues.CanonicalEqual(left: _values[i], right: other._values[i]))
            {
                return false;
            }
        }
        return true;
    }

    public override bool Equals(object? obj) => obj is ModelFactKey other && Equals(other);

    public override int GetHashCode()
    {
        var hc = new HashCode();
        foreach (var value in _values)
        {
            ModelValues.AddHash(ref hc, value);
        }
        return hc.ToHashCode();
    }
}

internal sealed record ModelVersion(
    long VersionId,
    bool IsRetracted,
    IReadOnlyDictionary<string, object?>? Values,
    string Note,
    DateTimeOffset RecordedAt);

internal sealed class ModelFact
{
    internal ModelFact(long factId, ModelFactKey key, List<ModelVersion> versions)
    {
        FactId = factId;
        Key = key;
        Versions = versions;
    }

    internal long FactId { get; }
    internal ModelFactKey Key { get; }
    internal List<ModelVersion> Versions { get; }

    internal ModelVersion? LatestVersion => Versions.Count > 0 ? Versions[^1] : null;
    internal bool IsPresent => LatestVersion is { IsRetracted: false };

    internal IReadOnlyDictionary<string, object?>? CurrentValues
    {
        get
        {
            var latest = LatestVersion;
            if (latest is null || latest.IsRetracted)
            {
                return null;
            }
            return latest.Values;
        }
    }

    internal ModelFact Clone() => new(FactId, Key, [.. Versions]);
}

internal sealed class ModelCurrentFact
{
    internal ModelCurrentFact(long factId, ModelFactKey key, IReadOnlyDictionary<string, object?> values)
    {
        FactId = factId;
        Key = key;
        Values = values;
    }

    internal long FactId { get; }
    internal ModelFactKey Key { get; }
    internal IReadOnlyDictionary<string, object?> Values { get; }
}

internal abstract class ModelFilter
{
    internal static ModelFilter EqualsValue(string propertyName, object value) =>
        new EqualsFilter(propertyName, ModelValues.CloneValue(value));

    internal static ModelFilter IsMissing(string propertyName) =>
        new MissingFilter(propertyName);

    internal static ModelFilter And(ModelFilter left, ModelFilter right) =>
        new BinaryFilter(left: left, right: right, isAnd: true);

    internal static ModelFilter Or(ModelFilter left, ModelFilter right) =>
        new BinaryFilter(left: left, right: right, isAnd: false);

    internal static ModelFilter Not(ModelFilter filter) => new NotFilter(filter);

    internal abstract bool Matches(ModelKindSpec kind, IReadOnlyDictionary<string, object?> values);

    private sealed class EqualsFilter(string propertyName, object? target) : ModelFilter
    {
        internal override bool Matches(ModelKindSpec kind, IReadOnlyDictionary<string, object?> values)
        {
            if (!kind.TryGetProperty(propertyName, out var prop))
            {
                var message = $"Unknown property '{propertyName}' on kind '{kind.Name}'.";
                throw new ArgumentException(message);
            }
            if (!values.TryGetValue(propertyName, out var actual) || actual is null)
            {
                return false;
            }
            if (prop.ClrType == typeof(FactFile))
            {
                if (actual is FactFile file && target is Hash<byte[]> targetHash)
                {
                    if (file.Hash.Equals(targetHash))
                    {
                        return true;
                    }
                    return false;
                }
                if (actual is FactFile fileA && target is FactFile fileB)
                {
                    if (fileA.Hash.Equals(fileB.Hash))
                    {
                        return true;
                    }
                    return false;
                }
                return false;
            }
            if (ModelValues.CanonicalEqual(left: actual, right: target))
            {
                return true;
            }
            return false;
        }
    }

    private sealed class MissingFilter(string propertyName) : ModelFilter
    {
        internal override bool Matches(ModelKindSpec kind, IReadOnlyDictionary<string, object?> values)
        {
            if (!kind.TryGetProperty(propertyName, out _))
            {
                var message = $"Unknown property '{propertyName}' on kind '{kind.Name}'.";
                throw new ArgumentException(message);
            }
            return !values.TryGetValue(propertyName, out var actual) || actual is null;
        }
    }

    private sealed class NotFilter(ModelFilter filter) : ModelFilter
    {
        internal override bool Matches(ModelKindSpec kind, IReadOnlyDictionary<string, object?> values)
        {
            return !filter.Matches(kind, values);
        }
    }

    private sealed class BinaryFilter(ModelFilter left, ModelFilter right, bool isAnd) : ModelFilter
    {
        internal override bool Matches(ModelKindSpec kind, IReadOnlyDictionary<string, object?> values)
        {
            if (isAnd)
            {
                if (left.Matches(kind, values) && right.Matches(kind, values))
                {
                    return true;
                }
                return false;
            }
            if (left.Matches(kind, values) || right.Matches(kind, values))
            {
                return true;
            }
            return false;
        }
    }
}

internal sealed class ModelPartition
{
    private readonly ReferenceModel _owner;
    private readonly Dictionary<string, string?> _inputFolders;
    private Dictionary<string, Dictionary<ModelFactKey, ModelFact>> _factsByKind;

    internal ModelPartition(
        ReferenceModel owner,
        ModelFactKey key,
        Dictionary<string, string?> inputFolders,
        Dictionary<string, Dictionary<ModelFactKey, ModelFact>> factsByKind)
    {
        _owner = owner;
        Key = key;
        _inputFolders = inputFolders;
        _factsByKind = factsByKind;
    }

    internal ModelFactKey Key { get; }
    internal IReadOnlyDictionary<string, string?> InputFolders => _inputFolders;
    internal ModelSchema Schema => _owner.Schema;

    internal ModelChangeSet NewChangeSet() => new(this);

    internal IReadOnlyList<ModelCurrentFact> QueryAllCurrent(string kindName)
    {
        var kind = Schema.RequireKind(kindName);
        var facts = _factsByKind[kind.Name];
        var result = new List<ModelCurrentFact>();
        foreach (var fact in facts.Values)
        {
            var current = fact.CurrentValues;
            if (current is not null)
            {
                result.Add(new ModelCurrentFact(fact.FactId, fact.Key, current));
            }
        }
        return result;
    }

    internal IReadOnlyList<ModelCurrentFact> QueryCurrent(string kindName, ModelFilter filter)
    {
        ArgumentNullException.ThrowIfNull(filter);
        var kind = Schema.RequireKind(kindName);
        var current = QueryAllCurrent(kindName);
        var result = new List<ModelCurrentFact>();
        foreach (var fact in current)
        {
            if (filter.Matches(kind, fact.Values))
            {
                result.Add(fact);
            }
        }
        return result;
    }

    internal IReadOnlyList<ModelVersion> GetVersionLog(string kindName, IReadOnlyDictionary<string, object?> keyValues)
    {
        var kind = Schema.RequireKind(kindName);
        var key = ModelValues.ExtractKey(kind.KeyProperties, keyValues);
        var facts = _factsByKind[kind.Name];
        if (!facts.TryGetValue(key, out var fact))
        {
            return [];
        }
        return [.. fact.Versions];
    }

    internal Dictionary<string, Dictionary<ModelFactKey, ModelFact>> CloneFactsByKind()
    {
        var cloned = new Dictionary<string, Dictionary<ModelFactKey, ModelFact>>(_factsByKind.Count, StringComparer.Ordinal);
        foreach (var (kindName, facts) in _factsByKind)
        {
            var kindCopy = new Dictionary<ModelFactKey, ModelFact>(facts.Count);
            foreach (var (key, fact) in facts)
            {
                kindCopy.Add(key, fact.Clone());
            }
            cloned.Add(kindName, kindCopy);
        }
        return cloned;
    }

    internal void CommitFacts(Dictionary<string, Dictionary<ModelFactKey, ModelFact>> nextFacts, long nextId)
    {
        _factsByKind = nextFacts;
        _owner.SetNextId(nextId);
    }

    internal void SetInputFolders(Dictionary<string, string?> inputFolders)
    {
        _inputFolders.Clear();
        foreach (var (name, path) in inputFolders)
        {
            _inputFolders[name] = path;
        }
    }

    internal long PeekNextId() => _owner.NextId;
}

internal sealed class ModelChangeSet
{
    private readonly ModelPartition _partition;
    private readonly List<ModelChangeOp> _ops = [];

    internal ModelChangeSet(ModelPartition partition)
    {
        _partition = partition;
    }

    internal bool Saved { get; private set; }

    internal void Record(
        string kindName,
        IReadOnlyDictionary<string, object?> values,
        string? note = null)
    {
        EnsureNotSaved();
        ArgumentNullException.ThrowIfNull(values);
        _ops.Add(new RecordOp(KindName: kindName, [ModelValues.CloneRow(values)], Note: note ?? string.Empty));
    }

    internal void RecordRange(
        string kindName,
        IEnumerable<IReadOnlyDictionary<string, object?>> facts,
        string? note = null)
    {
        EnsureNotSaved();
        ArgumentNullException.ThrowIfNull(facts);
        var copied = facts.Select(ModelValues.CloneRow).ToList();
        _ops.Add(new RecordOp(KindName: kindName, copied, Note: note ?? string.Empty));
    }

    internal void Retract(
        string kindName,
        IReadOnlyDictionary<string, object?> keyValues,
        string? note = null)
    {
        EnsureNotSaved();
        ArgumentNullException.ThrowIfNull(keyValues);
        _ops.Add(new RetractOp(KindName: kindName, [ModelValues.CloneRow(keyValues)], Note: note ?? string.Empty));
    }

    internal void RetractRange(
        string kindName,
        IEnumerable<IReadOnlyDictionary<string, object?>> keys,
        string? note = null)
    {
        EnsureNotSaved();
        ArgumentNullException.ThrowIfNull(keys);
        var copied = keys.Select(ModelValues.CloneRow).ToList();
        _ops.Add(new RetractOp(KindName: kindName, copied, Note: note ?? string.Empty));
    }

    internal void Rescan(
        string kindName,
        IEnumerable<IReadOnlyDictionary<string, object?>> facts,
        string? note = null)
    {
        EnsureNotSaved();
        ArgumentNullException.ThrowIfNull(facts);
        var copied = facts.Select(ModelValues.CloneRow).ToList();
        _ops.Add(new RescanOp(KindName: kindName, copied, Note: note ?? string.Empty));
    }

    internal ChangeCounts Save(DateTimeOffset recordedAt)
    {
        EnsureNotSaved();

        var schema = _partition.Schema;
        var plans = new Dictionary<string, KindDesiredPlan>(StringComparer.Ordinal);
        foreach (var kind in schema.Kinds)
        {
            plans.Add(kind.Name, new KindDesiredPlan());
        }

        // Validate and reduce all operations onto per-kind desired state before mutating anything.
        foreach (var op in _ops)
        {
            switch (op)
            {
                case RecordOp record:
                    {
                        var kind = schema.RequireKind(record.KindName);
                        var plan = plans[kind.Name];
                        foreach (var row in record.Rows)
                        {
                            var canonical = ModelValues.ValidateAndNormalizeFactRow(schema, kind, row);
                            var key = ModelValues.ExtractKey(kind.KeyProperties, canonical);
                            plan.SetPresent(key, canonical, record.Note);
                        }
                        break;
                    }
                case RetractOp retract:
                    {
                        var kind = schema.RequireKind(retract.KindName);
                        var plan = plans[kind.Name];
                        foreach (var row in retract.Keys)
                        {
                            var key = ModelValues.ValidateAndExtractRetractKey(kind, row);
                            plan.SetRetracted(key, retract.Note);
                        }
                        break;
                    }
                case RescanOp rescan:
                    {
                        var kind = schema.RequireKind(rescan.KindName);
                        var plan = plans[kind.Name];
                        plan.BeginRescan(rescan.Note);
                        foreach (var row in rescan.Rows)
                        {
                            var canonical = ModelValues.ValidateAndNormalizeFactRow(schema, kind, row);
                            var key = ModelValues.ExtractKey(kind.KeyProperties, canonical);
                            plan.SetPresent(key, canonical, rescan.Note);
                        }
                        break;
                    }
            }
        }

        var stagedFacts = _partition.CloneFactsByKind();
        var nextId = _partition.PeekNextId();
        var added = 0;
        var changed = 0;
        var retracted = 0;
        var unchanged = 0;

        foreach (var kind in schema.Kinds)
        {
            var plan = plans[kind.Name];
            if (!plan.Touched)
            {
                continue;
            }
            var facts = stagedFacts[kind.Name];
            var seenFiles = new List<SeenFile>();

            foreach (var entry in plan.Entries)
            {
                facts.TryGetValue(entry.Key, out var existing);
                var currentValues = existing?.CurrentValues;

                if (entry.IsPresent)
                {
                    if (currentValues is null)
                    {
                        added++;
                        var versionId = nextId++;
                        var factId = existing?.FactId ?? versionId;
                        var version = new ModelVersion(
                            versionId,
                            IsRetracted: false,
                            entry.Values!,
                            entry.Note,
                            recordedAt);
                        if (existing is null)
                        {
                            facts.Add(entry.Key, new ModelFact(factId, entry.Key, [version]));
                        }
                        else
                        {
                            existing.Versions.Add(version);
                        }
                    }
                    else if (ModelValues.FactRowsEqual(kind, currentValues, entry.Values!))
                    {
                        unchanged++;
                        AddFilesWithOtherTimes(seenFiles, currentValues, entry.Values!);
                    }
                    else
                    {
                        changed++;
                        var versionId = nextId++;
                        var version = new ModelVersion(
                            versionId,
                            IsRetracted: false,
                            entry.Values!,
                            entry.Note,
                            recordedAt);
                        existing!.Versions.Add(version);
                    }
                }
                else
                {
                    if (currentValues is null)
                    {
                        unchanged++;
                    }
                    else
                    {
                        retracted++;
                        var versionId = nextId++;
                        var version = new ModelVersion(
                            versionId,
                            IsRetracted: true,
                            Values: null,
                            entry.Note,
                            recordedAt);
                        existing!.Versions.Add(version);
                    }
                }
            }

            if (plan.RescanNote is not null)
            {
                foreach (var (key, fact) in facts)
                {
                    if (plan.ContainsKey(key))
                    {
                        continue;
                    }
                    if (fact.IsPresent)
                    {
                        retracted++;
                        var versionId = nextId++;
                        var version = new ModelVersion(
                            versionId,
                            IsRetracted: true,
                            Values: null,
                            plan.RescanNote,
                            recordedAt);
                        fact.Versions.Add(version);
                    }
                }
            }

            foreach (var seen in seenFiles)
            {
                UpdateTime(facts.Values, seen);
            }
        }

        _partition.CommitFacts(stagedFacts, nextId);
        Saved = true;
        return Counts.Of(added: added, changed: changed, retracted: retracted, unchanged: unchanged);
    }

    /// <summary>A recorded file that has the same content as before, but another time.</summary>
    private sealed record SeenFile(string PropertyName, FactFile File);

    private static void AddFilesWithOtherTimes(
        List<SeenFile> seenFiles,
        IReadOnlyDictionary<string, object?> before,
        IReadOnlyDictionary<string, object?> now)
    {
        foreach (var (name, value) in now)
        {
            if (value is not FactFile file || before[name] is not FactFile fileBefore)
            {
                continue;
            }
            if (file.ModifiedAt != fileBefore.ModifiedAt)
            {
                seenFiles.Add(new SeenFile(name, file));
            }
        }
    }

    /// <summary>Gives the time to every current fact that has the file, since it is the same file on disk.</summary>
    private static void UpdateTime(IEnumerable<ModelFact> facts, SeenFile seen)
    {
        foreach (var fact in facts)
        {
            if (fact.CurrentValues is not { } values)
            {
                continue;
            }
            if (!ModelValues.CanonicalEqual(left: values[seen.PropertyName], right: seen.File))
            {
                continue;
            }
            var updated = new Dictionary<string, object?>(values, StringComparer.Ordinal)
            {
                [seen.PropertyName] = seen.File,
            };
            fact.Versions[^1] = fact.Versions[^1] with
            {
                Values = updated,
            };
        }
    }

    private void EnsureNotSaved()
    {
        if (Saved)
        {
            throw new InvalidOperationException("This change set has already been saved.");
        }
    }

    private abstract record ModelChangeOp;

    private sealed record RecordOp(
        string KindName,
        List<Dictionary<string, object?>> Rows,
        string Note) : ModelChangeOp;

    private sealed record RetractOp(
        string KindName,
        List<Dictionary<string, object?>> Keys,
        string Note) : ModelChangeOp;

    private sealed record RescanOp(
        string KindName,
        List<Dictionary<string, object?>> Rows,
        string Note) : ModelChangeOp;

    private sealed class DesiredEntry
    {
        internal DesiredEntry(
            ModelFactKey key,
            bool isPresent,
            IReadOnlyDictionary<string, object?>? values,
            string note)
        {
            Key = key;
            IsPresent = isPresent;
            Values = values;
            Note = note;
        }

        internal ModelFactKey Key { get; }
        internal bool IsPresent { get; set; }
        internal IReadOnlyDictionary<string, object?>? Values { get; set; }
        internal string Note { get; set; }
    }

    private sealed class KindDesiredPlan
    {
        private readonly List<DesiredEntry> _entries = [];
        private readonly Dictionary<ModelFactKey, int> _indexByKey = [];

        internal string? RescanNote { get; private set; }
        internal IReadOnlyList<DesiredEntry> Entries => _entries;
        internal bool Touched => RescanNote is not null || _entries.Count > 0;

        internal bool ContainsKey(ModelFactKey key) => _indexByKey.ContainsKey(key);

        internal void BeginRescan(string note)
        {
            RescanNote = note;
            _entries.Clear();
            _indexByKey.Clear();
        }

        internal void SetPresent(
            ModelFactKey key,
            IReadOnlyDictionary<string, object?> values,
            string note)
        {
            Set(key, isPresent: true, values, note);
        }

        internal void SetRetracted(ModelFactKey key, string note)
        {
            Set(key, isPresent: false, values: null, note);
        }

        private void Set(
            ModelFactKey key,
            bool isPresent,
            IReadOnlyDictionary<string, object?>? values,
            string note)
        {
            if (_indexByKey.TryGetValue(key, out var index))
            {
                var entry = _entries[index];
                entry.IsPresent = isPresent;
                entry.Values = values;
                entry.Note = note;
                return;
            }
            _indexByKey.Add(key, _entries.Count);
            _entries.Add(new DesiredEntry(key, isPresent, values, note));
        }
    }
}

internal sealed class ReferenceModel
{
    private readonly Dictionary<ModelFactKey, ModelPartition> _partitions = [];

    internal ReferenceModel(ModelSchema schema)
    {
        ArgumentNullException.ThrowIfNull(schema);
        Schema = schema;
    }

    internal ModelSchema Schema { get; }
    internal long NextId { get; private set; } = 1;

    internal void SetNextId(long nextId)
    {
        NextId = nextId;
    }

    internal ModelPartition OpenPartition(
        IReadOnlyDictionary<string, object?> keyValues,
        PartitionMode mode,
        IReadOnlyDictionary<string, string?>? inputFolders = null)
    {
        ArgumentNullException.ThrowIfNull(keyValues);
        var key = ModelValues.ValidateAndExtractPartitionKey(Schema, keyValues);
        var exists = _partitions.TryGetValue(key, out var existing);

        switch (mode)
        {
            case PartitionMode.Open:
                if (!exists)
                {
                    throw new PartitionNotFoundException("Partition not found.");
                }
                existing!.SetInputFolders(BuildInputFolders(inputFolders));
                return existing;
            case PartitionMode.Create:
                if (exists)
                {
                    throw new PartitionExistsException("Partition already exists.");
                }
                return CreatePartition(key, inputFolders);
            case PartitionMode.OpenOrCreate:
                if (exists)
                {
                    existing!.SetInputFolders(BuildInputFolders(inputFolders));
                    return existing;
                }
                return CreatePartition(key, inputFolders);
            default:
                var message = $"Unknown partition mode: {mode}.";
                throw new ArgumentOutOfRangeException(nameof(mode), message);
        }
    }

    private Dictionary<string, string?> BuildInputFolders(IReadOnlyDictionary<string, string?>? inputFolders)
    {
        var folders = new Dictionary<string, string?>(StringComparer.Ordinal);
        foreach (var folder in Schema.InputFolders)
        {
            folders[folder] = null;
        }
        if (inputFolders is not null)
        {
            foreach (var (name, path) in inputFolders)
            {
                if (!Schema.HasInputFolder(name))
                {
                    var message = $"Undeclared input folder '{name}'.";
                    throw new ArgumentException(message);
                }
                folders[name] = path;
            }
        }
        return folders;
    }

    private ModelPartition CreatePartition(
        ModelFactKey key,
        IReadOnlyDictionary<string, string?>? inputFolders)
    {
        var folders = BuildInputFolders(inputFolders);

        var factsByKind = new Dictionary<string, Dictionary<ModelFactKey, ModelFact>>(
            Schema.Kinds.Count,
            StringComparer.Ordinal);
        foreach (var kind in Schema.Kinds)
        {
            factsByKind.Add(kind.Name, []);
        }

        NextId++;
        var partition = new ModelPartition(this, key, folders, factsByKind);
        _partitions.Add(key, partition);
        return partition;
    }
}

internal static class ModelValues
{
    internal static Dictionary<string, object?> CloneRow(IReadOnlyDictionary<string, object?> row)
    {
        var copy = new Dictionary<string, object?>(row.Count, StringComparer.Ordinal);
        foreach (var (name, value) in row)
        {
            copy.Add(name, CloneValue(value));
        }
        return copy;
    }

    internal static object? CloneValue(object? value)
    {
        if (value is byte[] bytes)
        {
            return bytes.ToArray();
        }
        return value;
    }

    internal static ModelFactKey ValidateAndExtractPartitionKey(
        ModelSchema schema,
        IReadOnlyDictionary<string, object?> values)
    {
        var allowed = new HashSet<string>(
            schema.PartitionKeyProperties.Select(static p => p.Name),
            StringComparer.Ordinal);
        foreach (var key in values.Keys)
        {
            if (!allowed.Contains(key))
            {
                var message = $"Unknown partition key property '{key}'.";
                throw new ArgumentException(message);
            }
        }

        var parts = new object[schema.PartitionKeyProperties.Count];
        for (var i = 0; i < schema.PartitionKeyProperties.Count; i++)
        {
            var prop = schema.PartitionKeyProperties[i];
            if (!values.TryGetValue(prop.Name, out var value) || value is null)
            {
                var message = $"Missing partition key property '{prop.Name}'.";
                throw new ArgumentException(message);
            }
            EnsureClrType(prop, value);
            parts[i] = CloneValue(value)!;
        }
        return new ModelFactKey(parts);
    }

    internal static Dictionary<string, object?> ValidateAndNormalizeFactRow(
        ModelSchema schema,
        ModelKindSpec kind,
        IReadOnlyDictionary<string, object?> row)
    {
        foreach (var name in row.Keys)
        {
            if (!kind.TryGetProperty(name, out _))
            {
                var message = $"Unknown property '{name}' on kind '{kind.Name}'.";
                throw new ArgumentException(message);
            }
        }

        var normalized = new Dictionary<string, object?>(kind.Properties.Count, StringComparer.Ordinal);
        foreach (var prop in kind.Properties)
        {
            row.TryGetValue(prop.Name, out var value);
            if (value is null)
            {
                if (!prop.IsOptional)
                {
                    var message = $"Missing required property '{prop.Name}' on kind '{kind.Name}'.";
                    throw new ArgumentException(message);
                }
                normalized.Add(prop.Name, value: null);
                continue;
            }
            EnsureClrType(prop, value);
            if (value is FactFile file && file.Folder is { } folder)
            {
                if (!schema.HasInputFolder(folder.Name))
                {
                    var message = $"Undeclared input folder '{folder.Name}'.";
                    throw new ArgumentException(message);
                }
            }
            normalized.Add(prop.Name, CloneValue(value));
        }
        return normalized;
    }

    internal static ModelFactKey ValidateAndExtractRetractKey(
        ModelKindSpec kind,
        IReadOnlyDictionary<string, object?> keyValues)
    {
        foreach (var (name, value) in keyValues)
        {
            if (!kind.TryGetProperty(name, out var prop))
            {
                var message = $"Unknown property '{name}' on kind '{kind.Name}'.";
                throw new ArgumentException(message);
            }
            if (!prop.IsKey && value is not null)
            {
                var message = $"Non-key property '{name}' cannot be set when retracting kind '{kind.Name}'.";
                throw new ArgumentException(message);
            }
        }

        var parts = new object[kind.KeyProperties.Count];
        for (var i = 0; i < kind.KeyProperties.Count; i++)
        {
            var prop = kind.KeyProperties[i];
            if (!keyValues.TryGetValue(prop.Name, out var value) || value is null)
            {
                var message = $"Missing key property '{prop.Name}' on kind '{kind.Name}'.";
                throw new ArgumentException(message);
            }
            EnsureClrType(prop, value);
            parts[i] = CloneValue(value)!;
        }
        return new ModelFactKey(parts);
    }

    internal static ModelFactKey ExtractKey(
        IReadOnlyList<ModelPropertySpec> keyProperties,
        IReadOnlyDictionary<string, object?> values)
    {
        var parts = new object[keyProperties.Count];
        for (var i = 0; i < keyProperties.Count; i++)
        {
            var prop = keyProperties[i];
            if (!values.TryGetValue(prop.Name, out var value) || value is null)
            {
                var message = $"Missing key property '{prop.Name}'.";
                throw new ArgumentException(message);
            }
            parts[i] = CloneValue(value)!;
        }
        return new ModelFactKey(parts);
    }

    internal static bool FactRowsEqual(
        ModelKindSpec kind,
        IReadOnlyDictionary<string, object?> left,
        IReadOnlyDictionary<string, object?> right)
    {
        foreach (var prop in kind.Properties)
        {
            left.TryGetValue(prop.Name, out var a);
            right.TryGetValue(prop.Name, out var b);
            if (!CanonicalEqual(left: a, right: b))
            {
                return false;
            }
        }
        return true;
    }

    internal static bool CanonicalEqual(object? left, object? right)
    {
        if (left is null && right is null)
        {
            return true;
        }
        if (left is null || right is null)
        {
            return false;
        }
        if (left is string sa && right is string sb)
        {
            if (StringComparer.Ordinal.Equals(sa, sb))
            {
                return true;
            }
            return false;
        }
        if (left is byte[] ba && right is byte[] bb)
        {
            if (ba.AsSpan().SequenceEqual(bb))
            {
                return true;
            }
            return false;
        }
        if (left is DateTimeOffset da && right is DateTimeOffset db)
        {
            if (da.UtcTicks == db.UtcTicks)
            {
                return true;
            }
            return false;
        }
        if (left is FactFile fa && right is FactFile fb)
        {
            if (!StringComparer.Ordinal.Equals(fa.Folder?.Name, fb.Folder?.Name))
            {
                return false;
            }
            if (!StringComparer.Ordinal.Equals(fa.Path, fb.Path))
            {
                return false;
            }
            if (fa.Hash.Equals(fb.Hash))
            {
                return true;
            }
            return false;
        }
        if (left.GetType() == right.GetType() && Equals(objA: left, objB: right))
        {
            return true;
        }
        return false;
    }

    internal static void AddHash(ref HashCode hc, object? value)
    {
        if (value is null)
        {
            hc.Add(0);
            return;
        }
        switch (value)
        {
            case string s:
                hc.Add(1);
                hc.Add(s, StringComparer.Ordinal);
                break;
            case byte[] bytes:
                hc.Add(2);
                hc.Add(bytes.Length);
                hc.AddBytes(bytes);
                break;
            case DateTimeOffset dto:
                hc.Add(3);
                hc.Add(dto.UtcTicks);
                break;
            case FactFile file:
                hc.Add(4);
                hc.Add(file.Folder?.Name ?? string.Empty, StringComparer.Ordinal);
                hc.Add(file.Path, StringComparer.Ordinal);
                hc.Add(file.Hash);
                break;
            default:
                hc.Add(5);
                hc.Add(value.GetType());
                hc.Add(value);
                break;
        }
    }

    private static void EnsureClrType(ModelPropertySpec prop, object value)
    {
        if (value.GetType() != prop.ClrType)
        {
            var message = $"Property '{prop.Name}' expects '{prop.ClrType.Name}', got '{value.GetType().Name}'.";
            throw new ArgumentException(message);
        }
    }
}
