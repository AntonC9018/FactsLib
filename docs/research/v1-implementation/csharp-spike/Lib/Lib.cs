using System.Collections;
using System.Linq.Expressions;
using System.Reflection;
namespace FactsLib;

[AttributeUsage(AttributeTargets.Class | AttributeTargets.Struct)] public sealed class FactAttribute : Attribute;
[AttributeUsage(AttributeTargets.Property | AttributeTargets.Parameter)] public sealed class FactKeyAttribute : Attribute;

public sealed class FileContent(string text) { public Stream OpenRead() => new MemoryStream(System.Text.Encoding.UTF8.GetBytes(text)); }

public static class FactMeta<T>
{
    public static int Size = 1; public static int[] KeySlots = [];
    public static Func<object?[], int, T> Read = (r, o) => (T)r[o]!;
    public static Action<T, object?[], int> Write = (v, r, o) => r[o] = v;
    public static void Register(int size, int[] keySlots, Func<object?[], int, T> r, Action<T, object?[], int> w)
        => (Size, KeySlots, Read, Write) = (size, keySlots, r, w);
}

/// Fake in-memory store: one flat row of slots per fact.
public sealed class FakeStore
{
    public readonly Dictionary<Type, List<object?[]>> Rows = new();
    public void Record<T>(T fact)
    {
        var row = new object?[FactMeta<T>.Size];
        FactMeta<T>.Write(fact, row, 0);
        if (!Rows.TryGetValue(typeof(T), out var l)) Rows[typeof(T)] = l = new();
        l.Add(row);
    }
    public IEnumerable<Accessor<T>> All<T>() =>
        Rows.GetValueOrDefault(typeof(T), new()).Select(r => new Accessor<T>(r, 0));
}

/// Reference to a row plus the offset of the value within it.
public readonly struct Accessor<T>(object?[] row, int offset) : IEquatable<Accessor<T>>
{
    public T Value => FactMeta<T>.Read(row, offset);
    public TLeaf Leaf<TLeaf>(int slot) => (TLeaf)row[offset + slot]!;
    public Accessor<TC> Nested<TC>(int slot) => new(row, offset + slot);
    public bool Equals(Accessor<T> o) =>
        row.AsSpan(offset, FactMeta<T>.Size).SequenceEqual(o.Slots0.AsSpan(o.Off, FactMeta<T>.Size));
    public override bool Equals(object? o) => o is Accessor<T> a && Equals(a);
    public override int GetHashCode() { var h = new HashCode(); foreach (var x in row.AsSpan(offset, FactMeta<T>.Size)) h.Add(x); return h.ToHashCode(); }
    public override string ToString() => typeof(T) == typeof(string) ? (string)row[offset]! : Value?.ToString() ?? "";
    public ReadOnlySpan<object?> Slots => row.AsSpan(offset, FactMeta<T>.Size);
    internal object?[] Slots0 => row; internal int Off => offset;
}

public sealed class FactCollection<T>(IReadOnlyList<Accessor<T>> items) : IEnumerable<Accessor<T>>
{
    public IEnumerable<Accessor<T>> SortedBy<TK>(Func<Accessor<T>, TK> key) => items.OrderBy(key);
    public IEnumerator<Accessor<T>> GetEnumerator() => items.GetEnumerator();
    IEnumerator IEnumerable.GetEnumerator() => GetEnumerator();
}

public readonly struct Inputs<TIn>(object?[] slots) { public T Get<T>(int i) => (T)slots[i]!; }
public readonly record struct AttemptInfo(string LogScope);
public sealed class Job<TIn, TOut>(Inputs<TIn> inputs)
{
    public Inputs<TIn> Inputs => inputs; public AttemptInfo Attempt => new("run=1 attempt=1");
    public object? Result; public string? Failure;
    public void Complete(TOut r) => Result = r;
    public void Fail(string m) => Failure = m;
}
public sealed class Chunk<TIn, TOut>(IReadOnlyList<Job<TIn, TOut>> jobs) { public IReadOnlyList<Job<TIn, TOut>> Jobs => jobs; }

public enum Cardinality { One, ZeroOrOne, Many, Record }
public static class OutputShape
{
    public static Cardinality Of(Type t)
    {
        if (Nullable.GetUnderlyingType(t) != null) return Cardinality.ZeroOrOne;
        if (t.IsArray) return Cardinality.Many;
        if (t.GetCustomAttribute<FactAttribute>() != null) return Cardinality.One;
        return Cardinality.Record;
    }
}

public abstract class Rule { public List<object> Builders = new(); public string Name = ""; public List<string> Steps = new(); public Cardinality Output; }
public sealed class Rule<TIn, TOut> : Rule
{
    public AnchorBuilder<TFact> Anchor<TFact>(Expression<Func<TIn, TFact>> sel) { Steps.Add("anchor " + sel); return new(this); }
    public LookupBuilder<TIn, TFact> Lookup<TFact>(Expression<Func<TIn, TFact?>> sel) { Steps.Add("lookup " + sel); return new(this); }
    public LookupBuilder<TIn, TFact> Lookup<TFact>(Expression<Func<TIn, TFact?>> sel) where TFact : struct { Steps.Add("lookup(struct?) " + sel); return new(this); }
    public SetLookupBuilder<TIn, TFact> LookupSet<TFact>(Expression<Func<TIn, FactCollection<TFact>>> sel) { Steps.Add("set " + sel); var b = new SetLookupBuilder<TIn, TFact>(this, sel); Builders.Add(b); return b; }
}
public sealed class AnchorBuilder<TFact>(Rule r)
{
    public AnchorBuilder<TFact> DependsOn<TP>(Expression<Func<TFact, TP>> p) { r.Steps.Add("dep " + p); return this; }
}
public class LookupBuilder<TIn, TFact>(Rule r)
{
    public Expression<Func<TIn, TFact, bool>>? WhereExpr;
    public LookupBuilder<TIn, TFact> Where(Expression<Func<TIn, TFact, bool>> w) { WhereExpr = w; r.Steps.Add("where " + w); return this; }
    public LookupBuilder<TIn, TFact> PickGreatest<TV>(Expression<Func<TFact, TV>> p) { r.Steps.Add("pick " + p); return this; }
}
public sealed class SetLookupBuilder<TIn, TFact>(Rule r, LambdaExpression sel)
{
    public Expression<Func<TIn, TFact, bool>>? WhereExpr; public LambdaExpression? MatchExpr;
    public LambdaExpression Selector => sel;
    public SetLookupBuilder<TIn, TFact> Where(Expression<Func<TIn, TFact, bool>> w) { WhereExpr = w; r.Steps.Add("where " + w); return this; }
    public SetLookupBuilder<TIn, TFact> Match<TO>(Expression<Func<TIn, FactCollection<TO>>> m) { MatchExpr = m; r.Steps.Add("match " + m); return this; }
    public SetLookupBuilder<TIn, TFact> DependsOn<TP>(Expression<Func<TFact, TP>> p) { r.Steps.Add("dep " + p); return this; }
    public SetLookupBuilder<TIn, TFact> BlockedIfEmpty() { r.Steps.Add("blockedIfEmpty"); return this; }
    public SetLookupBuilder<TIn, TFact> BlockedIfUnmatched() { r.Steps.Add("blockedIfUnmatched"); return this; }
}

public sealed class FactsBuilder
{
    public List<Rule> Rules = new();
    public void PartitionKey<T>() { }
    public void InputFolder(string n) { }
    public void Kind<T>() { }
    public Rule<TIn, TOut> Rule<TIn, TOut>(string name, int version)
    {
        var r = new Rule<TIn, TOut> { Name = name, Output = OutputShape.Of(typeof(TOut)) };
        Rules.Add(r); return r;
    }
}
public static class FileContentAccessors { extension(Accessor<FileContent> a) { public Stream OpenRead() => ((FileContent)a.Slots[0]!).OpenRead(); } }
public sealed class Pass { public void Run<TIn, TOut>(Rule<TIn, TOut> rule, int chunkSize, Func<Chunk<TIn, TOut>, CancellationToken, Task> f) { } }
public sealed class FakeRun : IDisposable
{
    public async Task ExecuteAll(Action<Pass> plan, CancellationToken ct) { plan(new Pass()); await Task.CompletedTask; }
    public void Finish() { } public void Dispose() { }
}
