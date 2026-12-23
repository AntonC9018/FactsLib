using System.Collections;
using System.Globalization;

namespace FactsLib;

/// <summary>One try of a job. It was saved with what the job reads before the host got the job.</summary>
public sealed class Attempt
{
    internal Attempt(AttemptId id, RunId run, string rule)
    {
        Id = id;
        LogScope = new AttemptLogScope(id, run, rule);
    }

    /// <summary>The id of the attempt in the database.</summary>
    public AttemptId Id { get; }

    /// <summary>
    /// The ids of the run and the attempt and the name of the rule, for <c>ILogger.BeginScope</c>. The key of the
    /// job is left out, since it may be private.
    /// </summary>
    public IReadOnlyList<KeyValuePair<string, object>> LogScope { get; }

    /// <summary>A log scope that loggers can also print as text.</summary>
    private sealed class AttemptLogScope(AttemptId id, RunId run, string rule) : IReadOnlyList<KeyValuePair<string, object>>
    {
        public int Count => 3;

        public KeyValuePair<string, object> this[int index]
        {
            get
            {
                return index switch
                {
                    0 => new KeyValuePair<string, object>("RunId", run.Value),
                    1 => new KeyValuePair<string, object>("AttemptId", id.Value),
                    2 => new KeyValuePair<string, object>("Rule", rule),
                    _ => throw new ArgumentOutOfRangeException(nameof(index)),
                };
            }
        }

        public IEnumerator<KeyValuePair<string, object>> GetEnumerator()
        {
            for (var i = 0; i < Count; i++)
            {
                yield return this[i];
            }
        }

        IEnumerator IEnumerable.GetEnumerator() => GetEnumerator();

        public override string ToString() =>
            string.Create(CultureInfo.InvariantCulture, $"RunId:{run} AttemptId:{id} Rule:{rule}");
    }
}
