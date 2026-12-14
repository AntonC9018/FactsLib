// Spike for FactsLib issue #30: can EF Core compose over the built-in SQLite storage?
//
// The "engine" side is plain SQL: generic bookkeeping tables (facts_version, facts_current,
// facts_job, facts_observation, facts_projection_hash), one generated table per fact kind with a
// column per stored property (facts_k_*), and generated views for current facts and the frontier.
// The "host" side is an EF Core model that maps those views and joins them with its own table.
//
// SHA-256 stands in for the engine's native BLAKE3; Hash<T> mixes in the value type only.

using System.Linq.Expressions;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using EntityFrameworkCore.Projectables;
using Microsoft.Data.Sqlite;
using Microsoft.EntityFrameworkCore;
using Microsoft.EntityFrameworkCore.Diagnostics;
using Microsoft.EntityFrameworkCore.Infrastructure;
using Microsoft.EntityFrameworkCore.Metadata;
using Microsoft.EntityFrameworkCore.Migrations;
using Microsoft.EntityFrameworkCore.Storage;
using Microsoft.EntityFrameworkCore.Storage.ValueConversion;
using Microsoft.Extensions.Logging;

var connection = new SqliteConnection("Data Source=:memory:");
connection.Open();
// The engine's native hash, exposed to SQL as a user-defined function (must be registered on
// every connection that runs such queries).
connection.CreateFunction<string, byte[]>("facts_hash_string", FactsHash.Compute, isDeterministic: true);
Engine.CreateSchemaAndData(connection);

Console.WriteLine("## Versions");
Console.WriteLine($"runtime            {System.Runtime.InteropServices.RuntimeInformation.FrameworkDescription}");
Console.WriteLine($"EF Core            {Info(typeof(DbContext).Assembly)}");
Console.WriteLine($"EF Core Sqlite     {Info(typeof(SqliteDbContextOptionsBuilderExtensions).Assembly)}");
Console.WriteLine($"Microsoft.Data.Sqlite {Info(typeof(SqliteConnection).Assembly)}");
Console.WriteLine("Projectables       6.0.6 (package version; the assembly is not stamped)");
Console.WriteLine($"SQLite             {Scalar(connection, "SELECT sqlite_version()")}");

Section("0. SQLite: WITH inside a subquery and inside a view");
Raw(connection, "subquery with WITH RECURSIVE in FROM",
    "SELECT x FROM (WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 4) "
    + "SELECT x FROM c) AS t WHERE x > 2");
Raw(connection, "scalar subquery with WITH in WHERE",
    "SELECT 7 WHERE 3 IN (WITH c(x) AS (VALUES (1), (3)) SELECT x FROM c)");
Raw(connection, "view whose body is WITH RECURSIVE (facts_v_frontier)",
    "SELECT job_id, rule, anchor_key, blocked FROM facts_v_frontier ORDER BY job_id");

Section("1. Hash<T> with a per-property value converter only");
using (var db = new PerPropertyDb(connection))
{
    HashTests(db);
}

Section("2a. Hash<T> converter for the CLR type: ConfigureConventions Properties<Hash<string>>() only");
using (var db = new PropertiesConventionDb(connection))
{
    HashTests(db);
}

Section("2b. Properties<Hash<string>>() + DefaultTypeMapping<Hash<string>>() + facts_hash DbFunction");
using (var db = new ConventionDb(connection))
{
    HashTests(db);
    var name = "Ivanov";
    Try("DbFunction on a captured string: StudentNameHash == FactsSql.Hash(name)",
        () => db.Extractions.Where(e => e.StudentNameHash == FactsSql.Hash(name)));
    Try("DbFunction on a column: e.StudentNameHash == FactsSql.Hash(a.StudentName)",
        () => from e in db.Extractions
              from a in db.Assignments
              where e.StudentNameHash == FactsSql.Hash(a.StudentName)
              select new { e.ImagePath, a.StudentName });
    Try("Projectable member: e.HasStudent(name) => StudentNameHash == name",
        () => db.Extractions.Where(e => e.HasStudent(name)));
}

Section("2c. Properties<Hash<string>>() only + facts_hash DbFunction with an explicit type mapping");
using (var db = new SafeDb(connection))
{
    var name = "Ivanov";
    Try("implicit conversion of a column: e.StudentNameHash == a.StudentName",
        () => from e in db.Extractions
              from a in db.Assignments
              where e.StudentNameHash == a.StudentName
              select new { e.ImagePath, a.StudentName });
    Try("DbFunction on a captured string: StudentNameHash == FactsSql.Hash(name)",
        () => db.Extractions.Where(e => e.StudentNameHash == FactsSql.Hash(name)));
    Try("DbFunction on a column: e.StudentNameHash == FactsSql.Hash(a.StudentName)",
        () => from e in db.Extractions
              from a in db.Assignments
              where e.StudentNameHash == FactsSql.Hash(a.StudentName)
              select new { e.ImagePath, a.StudentName });
}

Section("3. 2c plus an IQueryExpressionInterceptor rewriting op_Implicit on columns into FactsSql.Hash");
using (var db = new InterceptedDb(connection))
{
    Try("column implicit conversion rewritten: e.StudentNameHash == a.StudentName",
        () => from e in db.Extractions
              from a in db.Assignments
              where e.StudentNameHash == a.StudentName
              select new { e.ImagePath, a.StudentName });
    Try("constant implicit conversion: e.StudentNameHash == \"Ivanov\"",
        () => db.Extractions.Where(e => e.StudentNameHash == "Ivanov"));
}

Section("4. Model probes: DbFunctions over Hash<T>");
Probe("HasDbFunction(FactsSql.Hash) returning Hash<string>, converter per property only",
    () => new PerPropertyWithFunctionDb(connection));
Probe("HasDbFunction(Hash<string>.op_Implicit)", () => new ImplicitAsFunctionDb(connection));
using (var db = new ImplicitAsFunctionDbSafe(connection))
{
    Try("op_Implicit mapped via HasDbFunction, used on a column: e.StudentNameHash == a.StudentName",
        () => from e in db.Extractions
              from a in db.Assignments
              where e.StudentNameHash == a.StudentName
              select new { e.ImagePath, a.StudentName });
}

Section("5. Views composed with host tables and keyset paging");
using (var db = new ConventionDb(connection))
{
    Try("frontier (ToView over WITH RECURSIVE) without blocked jobs",
        () => db.Frontier.Where(j => !j.Blocked).OrderBy(j => j.JobId));
    long after = 0;
    for (var page = 1; page <= 4; page++)
    {
        var last = after;
        var chunk = db.Frontier.Where(j => j.JobId > last).OrderBy(j => j.JobId).Take(2).ToList();
        Console.WriteLine($"keyset page {page} after {last}: [{string.Join(", ", chunk)}]");
        if (chunk.Count == 0)
        {
            break;
        }
        after = chunk[^1].JobId;
    }
    Console.WriteLine(db.Frontier.Where(j => j.JobId > after).OrderBy(j => j.JobId).Take(2).ToQueryString());
    Console.WriteLine();
    Try("frontier package jobs whose student is in host group IA-2202 (frontier x extraction x assignment x host table)",
        () => from j in db.Frontier
              where j.Rule == "package"
              join e in db.Extractions on new { j.ScopeId, Key = j.AnchorKey }
                  equals new { e.ScopeId, Key = e.ImagePath }
              join a in db.Assignments on new { e.ScopeId, e.StudentNameHash }
                  equals new { a.ScopeId, a.StudentNameHash }
              join s in db.Students on a.StudentName equals s.Name
              where s.Group == "IA-2202"
              orderby j.JobId
              select new { j.JobId, j.Blocked, e.ImagePath, s.Name, s.Group });
    Try("current extractions (orphaned b.pdf hidden by the anchor-chain join)",
        () => db.Extractions.OrderBy(e => e.ImagePath));
    Try("frontier mapped with ToSqlQuery(WITH RECURSIVE ...) and composed",
        () => db.FrontierSql.Where(j => j.Rule == "package").OrderBy(j => j.JobId));
    Try("FromSqlRaw(WITH RECURSIVE ...) composed with Where/OrderBy/Take",
        () => db.Frontier.FromSqlRaw(Engine.FrontierBody).Where(j => !j.Blocked).OrderBy(j => j.JobId).Take(5));
    Try("shared-type property bag over facts_v_scan, EF.Property filter",
        () => db.Set<Dictionary<string, object>>("ScanBag")
            .Where(s => EF.Property<string>(s, "Path") != "a.pdf")
            .Select(s => new { Path = EF.Property<string>(s, "Path"), Version = EF.Property<long>(s, "VersionId") }));
    Try("shared-type property bag, indexer filter",
        () => db.Set<Dictionary<string, object>>("ScanBag")
            .Where(s => (string)s["Path"] == "c.pdf")
            .Select(s => new { Path = (string)s["Path"] }));
    Try("generic layout (one row per property value): current extractions with student_name hash",
        () => from c in db.CurrentPointers
              where c.Kind == "extraction"
                    && db.PropertyValues.Any(p => p.VersionId == c.VersionId && p.Property == "student_name"
                                                  && p.Hash == (Hash<string>)"Sidorov")
              select c.Key);
}

Section("6. Schema as public API");
using (var db = new MigrationsProbeDb(connection))
{
    var differ = db.GetService<IMigrationsModelDiffer>();
    var model = db.GetService<IDesignTimeModel>().Model;
    var ops = differ.GetDifferences(null, model.GetRelationalModel());
    Console.WriteLine("Initial migration operations for a host model mapping facts_* (ExcludeFromMigrations / ToView):");
    foreach (var op in ops)
    {
        Console.WriteLine($"  {op.GetType().Name} {(op as Microsoft.EntityFrameworkCore.Migrations.Operations.CreateTableOperation)?.Name}");
    }
    Console.WriteLine("GenerateCreateScript():");
    Console.WriteLine(db.Database.GenerateCreateScript().Trim());
    var version = db.Database.SqlQuery<string>($"SELECT value AS Value FROM facts_meta WHERE key = 'schema_version'").Single();
    Console.WriteLine($"facts_meta schema_version read through EF: {version}");
}

return;

static string Info(Assembly a) =>
    a.GetCustomAttribute<AssemblyInformationalVersionAttribute>()?.InformationalVersion.Split('+')[0] ?? "?";

static object? Scalar(SqliteConnection c, string sql)
{
    using var cmd = c.CreateCommand();
    cmd.CommandText = sql;
    return cmd.ExecuteScalar();
}

static void Section(string title) => Console.WriteLine($"\n## {title}\n");

static void Raw(SqliteConnection c, string name, string sql)
{
    Console.WriteLine($"### {name}\n{sql}");
    try
    {
        using var cmd = c.CreateCommand();
        cmd.CommandText = sql;
        using var r = cmd.ExecuteReader();
        var rows = new List<string>();
        while (r.Read())
        {
            rows.Add("(" + string.Join(", ", Enumerable.Range(0, r.FieldCount).Select(r.GetValue)) + ")");
        }
        Console.WriteLine($"=> OK [{string.Join(", ", rows)}]\n");
    }
    catch (Exception e)
    {
        Console.WriteLine($"=> THROWS {e.GetType().Name}: {e.Message}\n");
    }
}

static void Try(string name, Func<IQueryable> make)
{
    Console.WriteLine($"### {name}");
    Log.Buffer.Clear();
    try
    {
        var query = make();
        Console.WriteLine(query.ToQueryString());
        var rows = query.Cast<object>().ToList();
        Console.WriteLine($"=> TRANSLATED, rows: [{string.Join(", ", rows)}]");
    }
    catch (Exception e)
    {
        var message = string.Join(" ", e.Message.Split('\n', StringSplitOptions.TrimEntries | StringSplitOptions.RemoveEmptyEntries));
        Console.WriteLine($"=> THROWS {e.GetType().Name}: {(message.Length > 700 ? message[..700] + "..." : message)}");
    }
    foreach (var line in Log.Buffer)
    {
        Console.WriteLine($"   log: {line}");
    }
    Console.WriteLine();
}

static void Probe(string name, Func<DbContext> make)
{
    Console.WriteLine($"### {name}");
    try
    {
        using var db = make();
        _ = db.Model;
        Console.WriteLine("=> model builds\n");
    }
    catch (Exception e)
    {
        Console.WriteLine($"=> THROWS {e.GetType().Name}: {e.Message.Split('\n')[0]}\n");
    }
}

static void HashTests(FactsDb db)
{
    var someHash = (Hash<string>)"Ivanov";
    var name = "Ivanov";
    Try("captured Hash<string>: e.StudentNameHash == someHash",
        () => db.Extractions.Where(e => e.StudentNameHash == someHash));
    Try("explicit cast of a constant: e.StudentNameHash == (Hash<string>)\"Ivanov\"",
        () => db.Extractions.Where(e => e.StudentNameHash == (Hash<string>)"Ivanov"));
    Try("implicit conversion of a constant: e.StudentNameHash == \"Ivanov\"",
        () => db.Extractions.Where(e => e.StudentNameHash == "Ivanov"));
    Try("implicit conversion of a captured string: e.StudentNameHash == name",
        () => db.Extractions.Where(e => e.StudentNameHash == name));
    Try("operator != with a captured string",
        () => db.Extractions.Where(e => e.StudentNameHash != name));
    Try("Equals(Hash<string>) instance method",
        () => db.Extractions.Where(e => e.StudentNameHash.Equals(someHash)));
    Try("join on two converted columns (extraction x assignment)",
        () => from e in db.Extractions
              join a in db.Assignments on e.StudentNameHash equals a.StudentNameHash
              select new { e.ImagePath, a.StudentName, a.ThesisTitle });
    Try("where over two converted columns: e.StudentNameHash == a.StudentNameHash",
        () => from e in db.Extractions
              from a in db.Assignments
              where e.StudentNameHash == a.StudentNameHash
              select new { e.ImagePath, a.StudentName });
    Try("implicit conversion of a column: e.StudentNameHash == a.StudentName",
        () => from e in db.Extractions
              from a in db.Assignments
              where e.StudentNameHash == a.StudentName
              select new { e.ImagePath, a.StudentName });
    Try("implicit conversion of a column in the projection only",
        () => db.Assignments.Select(a => new { a.StudentName, Same = a.StudentNameHash == a.StudentName }));
}

// ----------------------------------------------------------------------------------------------
// Hash<T>: a property value the engine hashed; the value itself may not be stored.

public readonly struct Hash<T> : IEquatable<Hash<T>>
{
    private readonly byte[]? _bytes;

    public Hash(byte[] bytes) => _bytes = bytes;

    public ReadOnlySpan<byte> Bytes => _bytes;

    public static implicit operator Hash<T>(T value) => new(FactsHash.Compute(value));

    public static bool operator ==(Hash<T> left, Hash<T> right) => left.Equals(right);

    public static bool operator !=(Hash<T> left, Hash<T> right) => !left.Equals(right);

    public bool Equals(Hash<T> other) => Bytes.SequenceEqual(other.Bytes);

    public override bool Equals(object? obj) => obj is Hash<T> other && Equals(other);

    public override int GetHashCode() => _bytes is null ? 0 : BitConverter.ToInt32(_bytes, 0);

    public override string ToString() => Convert.ToHexString(Bytes)[..8];

    internal byte[] ToArray() => _bytes ?? [];
}

public sealed class HashConverter<T>() : ValueConverter<Hash<T>, byte[]>(h => h.ToArray(), b => new Hash<T>(b));

public static class FactsHash
{
    public static byte[] Compute<T>(T value) => value switch
    {
        string s => Digest("string", Encoding.UTF8.GetBytes(s)),
        long l => Digest("i64", BitConverter.GetBytes(l)),
        _ => throw new NotSupportedException(typeof(T).Name),
    };

    private static byte[] Digest(string type, byte[] payload)
    {
        using var h = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        h.AppendData(Encoding.ASCII.GetBytes(type));
        h.AppendData([0]);
        h.AppendData(payload);
        return h.GetHashAndReset();
    }
}

public static class FactsSql
{
    // Mapped to the facts_hash_string SQLite function; evaluates natively outside queries.
    public static Hash<string> Hash(string value) => value;
}

// ----------------------------------------------------------------------------------------------
// Entities. Fact kinds are mapped to the engine's generated "current" views, read-only.

public sealed partial class Extraction
{
    public long VersionId { get; set; }
    public long ScopeId { get; set; }
    public string ImagePath { get; set; } = ""; // key
    public Hash<string> StudentNameHash { get; set; } // student_name opted out of storage
    public long Orientation { get; set; }

    [Projectable]
    public bool HasStudent(string name) => StudentNameHash == name;

    public override string ToString() => $"{ImagePath}:{StudentNameHash}";
}

public sealed class Assignment
{
    public long VersionId { get; set; }
    public long ScopeId { get; set; }
    public string StudentName { get; set; } = ""; // key
    public Hash<string> StudentNameHash { get; set; }
    public string ThesisTitle { get; set; } = "";

    public override string ToString() => $"{StudentName}:{ThesisTitle}";
}

public sealed class FrontierJob
{
    public long JobId { get; set; }
    public long ScopeId { get; set; }
    public string Rule { get; set; } = "";
    public string AnchorKey { get; set; } = "";
    public bool Blocked { get; set; }

    public override string ToString() => $"{JobId}:{Rule}({AnchorKey}){(Blocked ? " blocked" : "")}";
}

// The same rows as FrontierJob, mapped with ToSqlQuery instead of ToView (one CLR type per entity).
public sealed class FrontierJobSql
{
    public long JobId { get; set; }
    public long ScopeId { get; set; }
    public string Rule { get; set; } = "";
    public string AnchorKey { get; set; } = "";
    public bool Blocked { get; set; }

    public override string ToString() => $"{JobId}:{Rule}({AnchorKey}){(Blocked ? " blocked" : "")}";
}

public sealed class CurrentPointer
{
    public long ScopeId { get; set; }
    public string Kind { get; set; } = "";
    public string Key { get; set; } = "";
    public long VersionId { get; set; }
}

public sealed class PropertyValue
{
    public long VersionId { get; set; }
    public string Property { get; set; } = "";
    public string? ValueText { get; set; }
    public Hash<string> Hash { get; set; }
}

public sealed class Student // host-owned table
{
    public int Id { get; set; }
    public string Name { get; set; } = "";
    public string Group { get; set; } = "";

    public override string ToString() => $"{Name}/{Group}";
}

// ----------------------------------------------------------------------------------------------
// Contexts. Each variant is its own type, so EF caches one model per variant.

public static class Log
{
    public static readonly List<string> Buffer = [];
}

public abstract class FactsDb(SqliteConnection connection) : DbContext
{
    public DbSet<Extraction> Extractions => Set<Extraction>();
    public DbSet<Assignment> Assignments => Set<Assignment>();
    public DbSet<FrontierJob> Frontier => Set<FrontierJob>();
    public DbSet<FrontierJobSql> FrontierSql => Set<FrontierJobSql>();
    public DbSet<CurrentPointer> CurrentPointers => Set<CurrentPointer>();
    public DbSet<PropertyValue> PropertyValues => Set<PropertyValue>();
    public DbSet<Student> Students => Set<Student>();

    protected virtual bool ConverterPerProperty => true;

    protected override void OnConfiguring(DbContextOptionsBuilder options) =>
        options.UseSqlite(connection)
            .UseProjectables()
            .LogTo(m => Log.Buffer.Add(string.Join(" ", m.Split('\n').Skip(1)).Trim()), LogLevel.Warning);

    protected override void OnModelCreating(ModelBuilder b)
    {
        b.Entity<Extraction>(e =>
        {
            e.ToView("facts_v_extraction").HasNoKey();
            HashProperty(e.Property(x => x.StudentNameHash));
        });
        b.Entity<Assignment>(e =>
        {
            e.ToView("facts_v_assignment").HasNoKey();
            HashProperty(e.Property(x => x.StudentNameHash));
        });
        b.Entity<FrontierJob>().ToView("facts_v_frontier").HasNoKey();
        b.Entity<FrontierJobSql>().ToSqlQuery(Engine.FrontierBody).HasNoKey();
        b.Entity<CurrentPointer>().ToTable("facts_current", t => t.ExcludeFromMigrations()).HasNoKey();
        b.Entity<PropertyValue>(e =>
        {
            e.ToTable("facts_property_value", t => t.ExcludeFromMigrations()).HasNoKey();
            HashProperty(e.Property(x => x.Hash));
        });
        // A fact kind without a CLR class: a shared-type entity (property bag) over its view.
        b.SharedTypeEntity<Dictionary<string, object>>("ScanBag", e =>
        {
            e.ToView("facts_v_scan").HasNoKey();
            e.Property<long>("VersionId");
            e.Property<long>("ScopeId");
            e.Property<string>("Path");
        });
        b.Entity<Student>().ToTable("students");
        SnakeCase(b);
    }

    private void HashProperty(Microsoft.EntityFrameworkCore.Metadata.Builders.PropertyBuilder<Hash<string>> p)
    {
        if (ConverterPerProperty)
        {
            p.HasConversion(new HashConverter<string>());
        }
    }

    protected static void SnakeCase(ModelBuilder b)
    {
        foreach (var entity in b.Model.GetEntityTypes())
        {
            foreach (var property in entity.GetProperties())
            {
                property.SetColumnName(string.Concat(property.Name.Select((c, i) =>
                    i > 0 && char.IsUpper(c) ? "_" + char.ToLowerInvariant(c) : char.ToLowerInvariant(c).ToString())));
            }
        }
    }
}

public sealed class PerPropertyDb(SqliteConnection c) : FactsDb(c);

public sealed class PropertiesConventionDb(SqliteConnection c) : FactsDb(c)
{
    protected override bool ConverterPerProperty => false;

    protected override void ConfigureConventions(ModelConfigurationBuilder c) =>
        c.Properties<Hash<string>>().HaveConversion<HashConverter<string>>();
}

public class ConventionDb(SqliteConnection c) : FactsDb(c)
{
    protected override bool ConverterPerProperty => false;

    protected override void ConfigureConventions(ModelConfigurationBuilder c)
    {
        c.Properties<Hash<string>>().HaveConversion<HashConverter<string>>();
        // Needed for DbFunction return values and other non-property scalars.
        c.DefaultTypeMapping<Hash<string>>().HasConversion<HashConverter<string>>();
    }

    protected override void OnModelCreating(ModelBuilder b)
    {
        base.OnModelCreating(b);
        b.HasDbFunction(typeof(FactsSql).GetMethod(nameof(FactsSql.Hash))!).HasName("facts_hash_string");
    }
}

// No DefaultTypeMapping: the function's return mapping is set on the function itself.
public class SafeDb(SqliteConnection c) : FactsDb(c)
{
    protected override bool ConverterPerProperty => false;

    protected override void ConfigureConventions(ModelConfigurationBuilder c) =>
        c.Properties<Hash<string>>().HaveConversion<HashConverter<string>>();

    protected override void OnModelCreating(ModelBuilder b)
    {
        base.OnModelCreating(b);
        b.HasDbFunction(typeof(FactsSql).GetMethod(nameof(FactsSql.Hash))!).HasName("facts_hash_string")
            .Metadata.TypeMapping = (RelationalTypeMapping)new ByteArrayTypeMapping("BLOB")
                .WithComposedConverter(new HashConverter<string>());
    }
}

public sealed class InterceptedDb(SqliteConnection c) : SafeDb(c)
{
    protected override void OnConfiguring(DbContextOptionsBuilder options)
    {
        base.OnConfiguring(options);
        options.AddInterceptors(new HashImplicitInterceptor());
    }
}

public sealed class PerPropertyWithFunctionDb(SqliteConnection c) : FactsDb(c)
{
    protected override void OnModelCreating(ModelBuilder b)
    {
        base.OnModelCreating(b);
        b.HasDbFunction(typeof(FactsSql).GetMethod(nameof(FactsSql.Hash))!).HasName("facts_hash_string");
    }
}

public sealed class ImplicitAsFunctionDb(SqliteConnection c) : FactsDb(c)
{
    protected override void OnModelCreating(ModelBuilder b)
    {
        base.OnModelCreating(b);
        b.HasDbFunction(typeof(Hash<string>).GetMethod("op_Implicit")!).HasName("facts_hash_string");
    }
}

public sealed class ImplicitAsFunctionDbSafe(SqliteConnection c) : ConventionDb(c)
{
    protected override void OnModelCreating(ModelBuilder b)
    {
        base.OnModelCreating(b);
        b.HasDbFunction(typeof(Hash<string>).GetMethod("op_Implicit")!).HasName("facts_hash_string");
    }
}

// A host model that maps engine objects next to its own table, to see what migrations would do.
public sealed class MigrationsProbeDb(SqliteConnection connection) : DbContext
{
    protected override void OnConfiguring(DbContextOptionsBuilder options) => options.UseSqlite(connection);

    protected override void ConfigureConventions(ModelConfigurationBuilder c) =>
        c.Properties<Hash<string>>().HaveConversion<HashConverter<string>>();

    protected override void OnModelCreating(ModelBuilder b)
    {
        b.Entity<Student>().ToTable("students");
        b.Entity<CurrentPointer>().ToTable("facts_current", t => t.ExcludeFromMigrations()).HasNoKey();
        b.Entity<Extraction>().ToView("facts_v_extraction").HasNoKey();
        b.Entity<FrontierJob>().ToView("facts_v_frontier").HasNoKey();
    }
}

// Rewrites `(Hash<string>)column` (op_Implicit on a non-constant) into FactsSql.Hash(column).
public sealed class HashImplicitInterceptor : IQueryExpressionInterceptor
{
    public Expression QueryCompilationStarting(Expression queryExpression, QueryExpressionEventData eventData) =>
        new Rewriter().Visit(queryExpression);

    private sealed class Rewriter : ExpressionVisitor
    {
        private static readonly MethodInfo HashString = typeof(FactsSql).GetMethod(nameof(FactsSql.Hash))!;

        protected override Expression VisitUnary(UnaryExpression node) =>
            node is { NodeType: ExpressionType.Convert, Method: { Name: "op_Implicit" } m }
            && m.DeclaringType == typeof(Hash<string>)
                ? Expression.Call(HashString, Visit(node.Operand))
                : base.VisitUnary(node);
    }
}

// ----------------------------------------------------------------------------------------------
// The engine's side: schema, generated views and sample data (scope "2026").

public static class Engine
{
    // Stale: an observation whose recorded projection hash differs from the current one, among
    // jobs whose anchor is current (not orphaned). Blocked: stale and downstream of another
    // stale job (outputs of a stale job observed by it, transitively).
    public const string FrontierBody = """
        WITH RECURSIVE
          live_job(job_id, scope_id, rule, anchor_key) AS (
            SELECT j.job_id, j.scope_id, j.rule, j.anchor_key
            FROM facts_job j
            JOIN facts_v_live_current a
              ON a.scope_id = j.scope_id AND a.kind = j.anchor_kind AND a.key = j.anchor_key),
          stale(job_id) AS (
            SELECT DISTINCT o.job_id
            FROM facts_observation o
            JOIN live_job l ON l.job_id = o.job_id
            LEFT JOIN facts_v_live_current c
              ON c.scope_id = o.scope_id AND c.kind = o.kind AND c.key = o.key
            LEFT JOIN facts_projection_hash h
              ON h.version_id = c.version_id AND h.projection = o.projection
            WHERE h.hash IS NOT o.observed_hash),
          downstream(job_id) AS (
            SELECT o.job_id FROM stale s
            JOIN facts_version v ON v.job_id = s.job_id
            JOIN facts_observation o ON o.scope_id = v.scope_id AND o.kind = v.kind AND o.key = v.key
            UNION
            SELECT o.job_id FROM downstream d
            JOIN facts_version v ON v.job_id = d.job_id
            JOIN facts_observation o ON o.scope_id = v.scope_id AND o.kind = v.kind AND o.key = v.key)
        SELECT l.job_id AS job_id, l.scope_id AS scope_id, l.rule AS rule, l.anchor_key AS anchor_key,
               l.job_id IN (SELECT job_id FROM downstream) AS blocked
        FROM live_job l
        WHERE l.job_id IN (SELECT job_id FROM stale)
        """;

    public static void CreateSchemaAndData(SqliteConnection c)
    {
        Exec(c, $"""
            CREATE TABLE facts_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
            INSERT INTO facts_meta VALUES ('schema_version', '1');
            CREATE TABLE facts_scope(scope_id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE);
            CREATE TABLE facts_job(job_id INTEGER PRIMARY KEY, scope_id INTEGER NOT NULL, rule TEXT NOT NULL,
              anchor_kind TEXT NOT NULL, anchor_key TEXT NOT NULL);
            CREATE TABLE facts_version(version_id INTEGER PRIMARY KEY, scope_id INTEGER NOT NULL,
              kind TEXT NOT NULL, key TEXT NOT NULL, job_id INTEGER, retracted INTEGER NOT NULL DEFAULT 0);
            CREATE TABLE facts_current(scope_id INTEGER NOT NULL, kind TEXT NOT NULL, key TEXT NOT NULL,
              version_id INTEGER NOT NULL, PRIMARY KEY (scope_id, kind, key));
            CREATE TABLE facts_projection_hash(version_id INTEGER NOT NULL, projection TEXT NOT NULL,
              hash BLOB NOT NULL, PRIMARY KEY (version_id, projection));
            CREATE TABLE facts_observation(job_id INTEGER NOT NULL, dependency TEXT NOT NULL,
              scope_id INTEGER NOT NULL, kind TEXT NOT NULL, key TEXT NOT NULL, projection TEXT NOT NULL,
              observed_hash BLOB, PRIMARY KEY (job_id, dependency));
            -- generic layout, for comparison: one row per stored property value
            CREATE TABLE facts_property_value(version_id INTEGER NOT NULL, property TEXT NOT NULL,
              value_text TEXT, hash BLOB NOT NULL, PRIMARY KEY (version_id, property));

            -- generated per fact kind: a column per stored property, plus hashes
            CREATE TABLE facts_k_scan(version_id INTEGER PRIMARY KEY, path TEXT NOT NULL, content_hash BLOB NOT NULL);
            CREATE TABLE facts_k_extraction(version_id INTEGER PRIMARY KEY, image_path TEXT NOT NULL,
              student_name_hash BLOB NOT NULL, orientation INTEGER NOT NULL);
            CREATE TABLE facts_k_assignment(version_id INTEGER PRIMARY KEY, student_name TEXT NOT NULL,
              student_name_hash BLOB NOT NULL, thesis_title TEXT NOT NULL);

            -- generated "current" views: pointer, not retracted, anchor chain current (ADR 0013)
            CREATE VIEW facts_v_scan AS
              SELECT v.version_id, v.scope_id, k.path
              FROM facts_current c
              JOIN facts_version v ON v.version_id = c.version_id AND v.retracted = 0
              JOIN facts_k_scan k ON k.version_id = v.version_id
              WHERE c.kind = 'scan';
            CREATE VIEW facts_v_assignment AS
              SELECT v.version_id, v.scope_id, k.student_name, k.student_name_hash, k.thesis_title
              FROM facts_current c
              JOIN facts_version v ON v.version_id = c.version_id AND v.retracted = 0
              JOIN facts_k_assignment k ON k.version_id = v.version_id
              WHERE c.kind = 'assignment';
            CREATE VIEW facts_v_extraction AS
              SELECT v.version_id, v.scope_id, k.image_path, k.student_name_hash, k.orientation
              FROM facts_current c
              JOIN facts_version v ON v.version_id = c.version_id AND v.retracted = 0
              JOIN facts_k_extraction k ON k.version_id = v.version_id
              JOIN facts_job j ON j.job_id = v.job_id
              JOIN facts_v_scan anchor ON anchor.scope_id = j.scope_id AND anchor.path = j.anchor_key
              WHERE c.kind = 'extraction';
            CREATE VIEW facts_v_live_current AS
              SELECT scope_id, 'scan' AS kind, path AS key, version_id FROM facts_v_scan
              UNION ALL SELECT scope_id, 'extraction', image_path, version_id FROM facts_v_extraction
              UNION ALL SELECT scope_id, 'assignment', student_name, version_id FROM facts_v_assignment;
            CREATE VIEW facts_v_frontier AS
            {FrontierBody};

            -- host-owned table in the same database
            CREATE TABLE students(id INTEGER PRIMARY KEY, name TEXT NOT NULL, "group" TEXT NOT NULL);
            INSERT INTO students(name, "group") VALUES ('Ivanov', 'IA-2201'), ('Petrov', 'IA-2201'), ('Sidorov', 'IA-2202');
            INSERT INTO facts_scope VALUES (1, '2026');
            INSERT INTO facts_job VALUES
              (1, 1, 'extract', 'scan', 'a.pdf'), (2, 1, 'extract', 'scan', 'b.pdf'), (3, 1, 'extract', 'scan', 'c.pdf'),
              (4, 1, 'package', 'extraction', 'a.pdf'), (5, 1, 'package', 'extraction', 'b.pdf'),
              (6, 1, 'package', 'extraction', 'c.pdf');
            """);

        // Scans: a.pdf changed (v1 -> v2), b.pdf retracted (v3 -> v4), c.pdf unchanged.
        Scan(c, 1, "a.pdf", "A1");
        Scan(c, 2, "a.pdf", "A2", current: true);
        Scan(c, 3, "b.pdf", "B1");
        Version(c, 4, "scan", "b.pdf", null, retracted: true, current: true);
        Scan(c, 5, "c.pdf", "C1", current: true);
        Extraction(c, 6, job: 1, "a.pdf", "Ivanov");
        Extraction(c, 7, job: 2, "b.pdf", "Petrov");
        Extraction(c, 8, job: 3, "c.pdf", "Sidorov");
        Assignment(c, 9, "Ivanov", "Old title", current: false);
        Assignment(c, 10, "Ivanov", "New title", current: true);
        Assignment(c, 11, "Petrov", "Petrov title", current: true);
        Assignment(c, 12, "Sidorov", "Old S title", current: false);
        Assignment(c, 13, "Sidorov", "New S title", current: true);

        Observe(c, 1, "anchor", "scan", "a.pdf", "content", 1);       // stale: a.pdf changed
        Observe(c, 2, "anchor", "scan", "b.pdf", "content", 3);       // orphaned: b.pdf retracted
        Observe(c, 3, "anchor", "scan", "c.pdf", "content", 5);       // up to date
        Observe(c, 4, "anchor", "extraction", "a.pdf", "student", 6); // ok, but downstream of job 1
        Observe(c, 4, "assignment", "assignment", "Ivanov", "thesis", 9); // stale -> stale and blocked
        Observe(c, 5, "anchor", "extraction", "b.pdf", "student", 7); // orphaned via anchor chain
        Observe(c, 6, "anchor", "extraction", "c.pdf", "student", 8);
        Observe(c, 6, "assignment", "assignment", "Sidorov", "thesis", 12); // stale, not blocked
    }

    private static void Scan(SqliteConnection c, long id, string path, string content, bool current = false)
    {
        Version(c, id, "scan", path, null, retracted: false, current);
        var h = FactsHash.Compute(content);
        Exec(c, "INSERT INTO facts_k_scan VALUES ($id, $p, $h)", ("$id", id), ("$p", path), ("$h", h));
        Exec(c, "INSERT INTO facts_projection_hash VALUES ($id, 'content', $h)", ("$id", id), ("$h", h));
    }

    private static void Extraction(SqliteConnection c, long id, long job, string path, string student)
    {
        Version(c, id, "extraction", path, job, retracted: false, current: true);
        var h = FactsHash.Compute(student);
        Exec(c, "INSERT INTO facts_k_extraction VALUES ($id, $p, $h, 0)", ("$id", id), ("$p", path), ("$h", h));
        Exec(c, "INSERT INTO facts_projection_hash VALUES ($id, 'student', $h)", ("$id", id), ("$h", h));
        Exec(c, "INSERT INTO facts_property_value VALUES ($id, 'image_path', $p, $ph), ($id, 'student_name', NULL, $h)",
            ("$id", id), ("$p", path), ("$ph", FactsHash.Compute(path)), ("$h", h));
    }

    private static void Assignment(SqliteConnection c, long id, string student, string title, bool current)
    {
        Version(c, id, "assignment", student, null, retracted: false, current);
        Exec(c, "INSERT INTO facts_k_assignment VALUES ($id, $s, $h, $t)",
            ("$id", id), ("$s", student), ("$h", FactsHash.Compute(student)), ("$t", title));
        Exec(c, "INSERT INTO facts_projection_hash VALUES ($id, 'thesis', $h)",
            ("$id", id), ("$h", FactsHash.Compute(title)));
    }

    private static void Version(SqliteConnection c, long id, string kind, string key, long? job, bool retracted, bool current)
    {
        Exec(c, "INSERT INTO facts_version VALUES ($id, 1, $k, $key, $job, $r)",
            ("$id", id), ("$k", kind), ("$key", key), ("$job", (object?)job ?? DBNull.Value), ("$r", retracted ? 1 : 0));
        if (current)
        {
            Exec(c, "INSERT OR REPLACE INTO facts_current VALUES (1, $k, $key, $id)", ("$k", kind), ("$key", key), ("$id", id));
        }
    }

    private static void Observe(SqliteConnection c, long job, string dependency, string kind, string key, string projection, long version) =>
        Exec(c, """
            INSERT INTO facts_observation
            SELECT $job, $d, 1, $k, $key, $p, hash FROM facts_projection_hash WHERE version_id = $v AND projection = $p
            """, ("$job", job), ("$d", dependency), ("$k", kind), ("$key", key), ("$p", projection), ("$v", version));

    private static void Exec(SqliteConnection c, string sql, params (string Name, object Value)[] args)
    {
        using var cmd = c.CreateCommand();
        cmd.CommandText = sql;
        foreach (var (name, value) in args)
        {
            cmd.Parameters.AddWithValue(name, value);
        }
        cmd.ExecuteNonQuery();
    }
}
