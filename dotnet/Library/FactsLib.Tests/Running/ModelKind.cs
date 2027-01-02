namespace FactsLib.Tests;

/// <summary>What one job says that a fact is.</summary>
internal sealed record ModelCandidate(string Job, object Value);

/// <summary>A fact that several jobs output. The first candidate counts.</summary>
internal sealed record ModelCollision(object Key, List<ModelCandidate> Candidates, bool Differs, bool HasManualEntry);

/// <summary>What a user entered. The value is null if they retracted the fact.</summary>
internal sealed record ModelEntry(object Key, object? Value);

/// <summary>A manual entry, and what the jobs output then and now.</summary>
internal sealed record ModelOutdatedEntry(ModelEntry Entry, object? JobsThen, object? JobsNow);

/// <summary>Says what jobs and users make of the facts of one kind, in the simplest way that is right.</summary>
/// <param name="findPlace">
/// Returns the place of the anchor fact of the job with this name, or null if that is not current.
/// </param>
internal sealed class ModelKind<TKey, TFact>(Func<string, int?> findPlace)
    where TKey : notnull
    where TFact : class
{
    /// <summary>In the order in which they were first saved.</summary>
    private readonly List<ModelFact> _facts = [];

    internal IEnumerable<(TKey Key, TFact Value)> Current
    {
        get
        {
            return _facts.Select(fact => (fact.Key, Value: FindCurrent(fact)))
                .Where(static fact => fact.Value is not null)
                .Select(static fact => (fact.Key, fact.Value!));
        }
    }

    internal IEnumerable<ModelEntry> Entries
    {
        get
        {
            return _facts.Where(static fact => fact.Entry is not null)
                .Select(static fact => new ModelEntry(Key: fact.Key, Value: fact.Entry!.Value));
        }
    }

    /// <summary>Those whose jobs changed since, unless they now agree.</summary>
    internal IEnumerable<ModelOutdatedEntry> OutdatedEntries
    {
        get
        {
            foreach (var fact in _facts)
            {
                if (fact.Entry is not { } entry)
                {
                    continue;
                }
                var now = FindJobsValue(fact);
                if (!Equals(now, entry.JobsThen) && !Equals(now, entry.Value))
                {
                    yield return new ModelOutdatedEntry(
                        new ModelEntry(Key: fact.Key, Value: entry.Value),
                        JobsThen: entry.JobsThen,
                        JobsNow: now);
                }
            }
        }
    }

    internal IEnumerable<ModelCollision> Collisions
    {
        get
        {
            foreach (var fact in _facts)
            {
                var candidates = FindCandidates(fact);
                if (candidates.Count < 2)
                {
                    continue;
                }
                var values = candidates.Select(static candidate => candidate.Output.Value);
                var differs = values.Distinct().Count() > 1;
                var named = candidates
                    .Select(static candidate => new ModelCandidate(candidate.Job, candidate.Output.Value))
                    .ToList();
                yield return new ModelCollision(
                    fact.Key,
                    named,
                    Differs: differs,
                    HasManualEntry: fact.Entry is not null);
            }
        }
    }

    internal TFact? FindCurrent(TKey key)
    {
        var fact = Find(key);
        if (fact is null)
        {
            return null;
        }
        var current = FindCurrent(fact);
        return current;
    }

    /// <summary>Returns the job whose version counts, if it is one of a job.</summary>
    internal string? FindHolder(TKey key) => FindMaker(key)?.Job;

    /// <summary>Returns the attempt that output the current version, if one did.</summary>
    internal ModelTry? FindMaker(TKey key)
    {
        if (Find(key) is not { Entry: null } fact)
        {
            return null;
        }
        var holder = FindCandidates(fact)
            .FirstOrDefault();
        return holder?.Output.MadeBy;
    }

    /// <summary>Returns when the fact joined, as seen by the jobs that it anchors, or null if it is not current.</summary>
    internal int? FindPlace(TKey key)
    {
        if (Find(key) is not { } fact || FindCurrent(fact) is null)
        {
            return null;
        }
        var places = FindCandidates(fact)
            .Select(static candidate => candidate.Place)
            .ToList();
        if (fact.Entry is { } entry)
        {
            places.Add(entry.Joined);
        }
        return places.Min();
    }

    /// <summary>Replaces everything that a job outputs.</summary>
    internal void SetOutputs(ModelTry madeBy, Dictionary<TKey, TFact> outputs, int save)
    {
        var job = madeBy.Job;
        foreach (var fact in _facts.Where(fact => !outputs.ContainsKey(fact.Key)))
        {
            fact.Outputs.Remove(job);
        }
        foreach (var (key, value) in outputs)
        {
            var fact = FindOrAdd(key);
            var old = fact.Outputs.GetValueOrDefault(job);
            // The same value again is no new version.
            var maker = old is not null && Equals(old.Value, value) ? old.MadeBy : madeBy;
            fact.Outputs[job] = new ModelOutput(value, Joined: old?.Joined ?? save, maker);
        }
    }

    /// <param name="key">The fact.</param>
    /// <param name="value">Null retracts it.</param>
    /// <param name="save">The number of the save.</param>
    internal ChangeCounts Enter(TKey key, TFact? value, int save)
    {
        var fact = FindOrAdd(key);
        var jobsValue = FindJobsValue(fact);
        var old = fact.Entry;
        var joined = old?.Value is null ? save : old.Joined;
        var entry = new EnteredValue(Value: value, joined, JobsThen: jobsValue);
        if (old is not null && entry.IsSame(old))
        {
            return Counts.Of(unchanged: 1);
        }
        fact.Entry = entry;
        return Counts.Of(manualEntries: 1);
    }

    internal ChangeCounts Withdraw(TKey key)
    {
        if (Find(key) is not { Entry: not null } fact)
        {
            return Counts.Of(unchanged: 1);
        }
        fact.Entry = null;
        return Counts.Of(withdrawnEntries: 1);
    }

    private TFact? FindCurrent(ModelFact fact)
    {
        if (fact.Entry is { } entry)
        {
            return entry.Value;
        }
        var value = FindJobsValue(fact);
        return value;
    }

    private TFact? FindJobsValue(ModelFact fact)
    {
        return FindCandidates(fact)
            .FirstOrDefault()
            ?.Output
            .Value;
    }

    /// <summary>
    /// Returns the outputs of the jobs that still exist, in the order in which they count. All jobs that output the
    /// same fact are of one rule here, so ties go to the job's key.
    /// </summary>
    private List<PlacedOutput> FindCandidates(ModelFact fact)
    {
        var candidates = new List<PlacedOutput>();
        foreach (var (job, output) in fact.Outputs)
        {
            if (findPlace(job) is { } anchorPlace)
            {
                var place = Math.Max(val1: output.Joined, val2: anchorPlace);
                candidates.Add(new PlacedOutput(job, output, place));
            }
        }
        return candidates
            .OrderBy(static candidate => candidate.Place)
            .ThenBy(static candidate => candidate.Job, StringComparer.Ordinal)
            .ToList();
    }

    private ModelFact? Find(TKey key) => _facts.Find(fact => EqualityComparer<TKey>.Default.Equals(fact.Key, key));

    private ModelFact FindOrAdd(TKey key)
    {
        if (Find(key) is { } found)
        {
            return found;
        }
        var fact = new ModelFact(key);
        _facts.Add(fact);
        return fact;
    }

    private sealed class ModelFact(TKey key)
    {
        internal TKey Key { get; } = key;

        /// <summary>What each job output last, by its name.</summary>
        internal Dictionary<string, ModelOutput> Outputs { get; } = [];

        internal EnteredValue? Entry { get; set; }
    }

    /// <param name="Value">The fact.</param>
    /// <param name="Joined">The number of the save since which the job outputs the fact.</param>
    /// <param name="MadeBy">The first attempt of the job since which it outputs this value.</param>
    private sealed record ModelOutput(TFact Value, int Joined, ModelTry MadeBy);

    private sealed record PlacedOutput(string Job, ModelOutput Output, int Place);

    private sealed record EnteredValue(TFact? Value, int Joined, TFact? JobsThen)
    {
        /// <summary>Compares all but when they joined.</summary>
        internal bool IsSame(EnteredValue other) =>
            Equals(Value, other.Value) && Equals(JobsThen, other.JobsThen);
    }
}
