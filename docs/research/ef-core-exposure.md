# Can the Engine Expose Its Tables and Queries to EF Core as Entities and Views?

Research note for [Issue #30][i30] on the [Wayfinder map][i1]. Context: [#18][i18] (query
filters), [#7][i7] (storage abstraction), [#11][i11] and [#6][i6] (dependency representation,
staleness).

Every EF claim below was checked in a spike under [`ef-core-exposure/spike/`][spike]
([`Program.cs`][prog], captured [`output.txt`][out]; `Lnnn` links point into that file). It builds
a small engine schema in SQLite (generic bookkeeping tables, a generated table per fact kind,
generated "current" and frontier views) and an EF model that maps those views and joins them with
a host table. SHA-256 stands in for BLAKE3.

| Component | Version |
| :--- | :--- |
| EF Core, `Microsoft.EntityFrameworkCore.Sqlite` | 10.0.16 on .NET 10.0.12 |
| Same, re-run | 11.0.1 on .NET 11 RC1: identical output ([L466][L466]) |
| SQLite (bundled `e_sqlite3`) | 3.54.0 (EF 10 run), 3.53.4 (EF 11 run) |
| `EntityFrameworkCore.Projectables` | 6.0.6 |
| dotnet/efcore source read at | [`v10.0.16`][ef] (`39e202b`) |

---

## Short Answer

**Yes, for the built-in SQLite storage and a C# host using EF Core.** If the engine generates one
table per fact kind with a column per stored property, and publishes "current" facts and the
frontier as SQL views, EF maps them as keyless entity types and composes host filters, host tables
and engine queries into **one** SQL statement. In the spike, a frontier query over a recursive CTE,
joined with current extractions, current assignments (on a hash column) and the host's `students`
table, filtered on a host column, ran as a single `SELECT` ([L331][L331]).

What it takes:

- **Layout**: a generated table per fact kind (`facts_k_<kind>`) and a generated view per kind
  (`facts_v_<kind>`) that applies the current pointer, retraction and the anchor chain (ADR 0013).
  A generic layout is mappable, but only through the same per-kind views (§1).
- **Hashes**: a `Hash<T>` struct with a value converter to `byte[]` translates for comparisons
  with constants, captured variables and other hash columns. EF **ignores the overloaded `==`**
  and emits SQL `=`; the implicit conversion `T → Hash<T>` works only where EF can evaluate it
  before translation. On a column it either throws or, with one documented configuration,
  translates to a **silently wrong `CAST`** (§2).
- **Views**: SQLite allows `WITH RECURSIVE` in views and in subqueries, and EF composes over
  `ToView`, `ToSqlQuery` and `FromSql` with such bodies (§3). The catch is cost: a recursive CTE is
  never flattened, so the host's filters do not reach inside it.
- **API**: a `FactsLib.EntityFrameworkCore` package with `ConfigureConventions`, `OnModelCreating`
  and options extensions that map views (never touched by host migrations), a `facts_hash` SQL
  function, a parameterized frontier source and a schema version check (§5).

**What it replaces.** For an EF host on the built-in SQLite storage: ad hoc *read* filters on facts
and the frontier, meaning property predicates, joins with host data, ordering and keyset paging.
It does **not** replace lookup declarations or projections (ADR 0002, 0003): those are
declarations the engine records and evaluates itself, not queries. It does nothing for custom
storage, and non-C# hosts get only the views as plain SQL (§7).

## Recommendation

**Not in the v1 API. Make the v1 storage layout EF-ready, and ship the EF package after v1.**

- v1 keeps the planned baseline: engine-named queries (`QueryFrontier`, `ListCurrent`, …) with a
  minimal filter (scope, kind, rule, blocked and failed options) plus **key lists**. A host that
  needs a richer selection runs its own query and passes keys (§6).
- v1 storage decisions that keep EF possible later, at little cost:
  1. A generated table per fact kind, a column per stored property, a hash column per property.
  2. The ADR 0013 "current" join as a real SQL view per kind with stable names. Views are the
     public read contract; tables stay private.
  3. Per-property **value** hashes that do not mix in the property's identity, or a second hash
     column that does not (§2.4). Otherwise hash columns of two kinds never join, and `Hash<T>`
     cannot be computed from a `T` alone.
  4. `facts_meta.schema_version` (already planned in #7), bumped on any view change.
  5. One SQLite library per process when the host also opens the file (§5.4).
- After v1: `FactsLib.EntityFrameworkCore` with the API in §5, once the schema settles (#25).

---

## 1. Storage Layout

Three candidate layouts for property values (ADR 0011 stores readable values by default):

- **Table per fact kind**:
  `facts_k_extraction(version_id, image_path, student_name_hash, orientation)`. EF maps it
  directly: one entity type per kind with typed columns, `ToView` over a per-kind current view.
  Indexes per property serve the engine's lookups too.
- **Row per property value** (EAV):
  `facts_property_value(version_id, property, value_text, value_int, hash)`. The table maps as an
  entity, but a typed fact kind needs a pivot view per kind (`MAX(CASE WHEN property = 'x' …)`),
  whose filtered columns use no index, or one `EXISTS` per filtered property ([L432][L432]).
- **Blob per version**: `facts_version(version_id, content)`. Only as JSON: EF 8+ maps JSON columns
  on SQLite ([what's new in EF 8][ef8json]), translated to `json_extract`, with no index unless
  one expression index per property. A binary blob is opaque to SQL.

**The table per kind is the only layout EF maps without a translation layer.** Every layout still
needs a per-kind view, because "current" is not a column: ADR 0013 makes a derived fact current
only while its anchor chain is. The table per kind costs DDL at declaration time and makes table
and column names public once views expose them, so renaming a property becomes a schema change
(schema evolution of stored facts is open on the map).

The current view the spike generates (`Engine` in [`Program.cs`][prog]):

```sql
CREATE VIEW facts_v_extraction AS
  SELECT v.version_id, v.scope_id, k.image_path, k.student_name_hash, k.orientation
  FROM facts_current c
  JOIN facts_version v ON v.version_id = c.version_id AND v.retracted = 0   -- retraction
  JOIN facts_k_extraction k ON k.version_id = v.version_id
  JOIN facts_job j ON j.job_id = v.job_id                                  -- producing job
  JOIN facts_v_scan anchor                                                  -- anchor chain
    ON anchor.scope_id = j.scope_id AND anchor.path = j.anchor_key
  WHERE c.kind = 'extraction';
```

Retracting `b.pdf` hid its extraction without touching it ([L341][L341]). Deeper chains nest
views. SQLite flattens a view into the outer query when a long list of conditions holds (no
`DISTINCT`, `LIMIT`, aggregate or window function, among others), so a chain stays one join per
level ([query optimizer, flattening][sqflat]).

**EF mapping options:**

- **Keyless entity types over views** fit best. They "are never tracked for changes … and
  therefore are never inserted, updated or deleted", and a `ToView` mapping is "a read-only query
  source" ([keyless entity types][efkeyless]). SQLite views are read-only anyway
  ([CREATE VIEW][sqview]), so a host cannot write engine state by accident.
- **Shared-type entity types (property bags)** map a fact kind without a CLR class:
  `SharedTypeEntity<Dictionary<string, object>>("ScanBag", …).ToView("facts_v_scan")`
  ([docs][efshared]). Filters through `EF.Property<string>(s, "Path")` and through the indexer
  both translated ([L420][L420]). Useful for tools that read any declared kind; hosts with POCO
  fact kinds (the C# direction in #6) map the POCOs. Two entity types on one view fail to build
  ("no relationship between their primary keys"), so each view gets one entity type.
- **`ToSqlQuery`** (a defining query) maps an entity to SQL text instead of a view. EF composed
  over a `WITH RECURSIVE` body ([L347][L347]). A CLR type backs only one non-shared entity type, so
  a second mapping of the same rows needs its own type.
- **Owned types** are not needed: fact kinds have flat typed properties and no lists (ADR 0014).
  File content (ADR 0016) is four flat columns, or a complex type if wanted.

## 2. Properties Whose Values Are Not Stored: `Hash<T>`

A property that opts out of storage (ADR 0011) leaves only its hash. The spike's type:

```csharp
public readonly struct Hash<T> : IEquatable<Hash<T>>
{
    private readonly byte[]? _bytes;
    public Hash(byte[] bytes) => _bytes = bytes;
    public static implicit operator Hash<T>(T value) => new(FactsHash.Compute(value)); // native
    public static bool operator ==(Hash<T> l, Hash<T> r) => l.Equals(r);
    public static bool operator !=(Hash<T> l, Hash<T> r) => !l.Equals(r);
    public bool Equals(Hash<T> other) => Bytes.SequenceEqual(other.Bytes);
    // ...
}

public sealed class HashConverter<T>()
    : ValueConverter<Hash<T>, byte[]>(h => h.ToArray(), b => new Hash<T>(b));
```

### 2.1 Spike verdict

Three configurations: **A** `HasConversion` per property; **B**
`ConfigureConventions(c => c.Properties<Hash<string>>().HaveConversion<…>())`; **C** B plus
`c.DefaultTypeMapping<Hash<string>>().HasConversion<…>()`. `e` is an extraction, `a` an
assignment, `someHash` a captured `Hash<string>`, `name` a captured `string`.

| Expression | A and B | C | Output |
| :--- | :--- | :--- | :--- |
| `e.StudentNameHash == someHash` | `= @someHash` ✅ | ✅ | [L28][L28] |
| `… == (Hash<string>)"Ivanov"` | `= X'7F8E…'` ✅ | ✅ | [L36][L36] |
| `… == "Ivanov"` (implicit) | `= X'7F8E…'` ✅ | ✅ | [L42][L42] |
| `… == name` (implicit) | `= @p`, hashed in .NET ✅ | ✅ | [L48][L48] |
| `!=`, `.Equals(someHash)` | `<> @p`, `= @someHash` ✅ | ✅ | [L56][L56] |
| `join … equals a.StudentNameHash` | `INNER JOIN … ON` hash `=` hash ✅ | ✅ | [L72][L72] |
| `… == a.StudentName` (column) | throws ✅ | **`CAST(… AS BLOB)`** ❌ | [L85][L85], [L221][L221] |
| same, in final `Select` | in .NET ✅ | `CAST`, all `False` ❌ | [L88][L88], [L228][L228] |
| `… == FactsSql.Hash(a.StudentName)` | see §2.2 ✅ | `facts_hash_string(…)` ✅ | [L241][L241] |

EF Core 11.0.1 gave identical results. "Throws" is the safe outcome: "could not be translated".
The `CAST` compares the hash bytes with the raw name and silently finds nothing (0 rows). The
mapped function needs a return type mapping in every configuration; A and B fail to build without
one set on the function ([L296][L296]), as §2.2 shows.

### 2.2 Why

- **The overloaded `==` is never called.** EF's SQL translator builds the comparison from the node
  type and the translated operands, `MakeBinary(nodeType, sqlLeft, sqlRight, typeMapping: null)`,
  and does not read `BinaryExpression.Method` ([`RelationalSqlTranslatingExpressionVisitor`,
  L305–L316][efbin]). The converter applies to both sides, so SQL compares stored bytes, which
  matches `SequenceEqual` here; any other semantics in `==` would be lost.
- **Implicit conversions of constants and captured variables run in .NET.** Before compiling, EF
  evaluates every subtree that does not depend on the query's rows ([`QueryCompiler`, L76][efqc];
  [`ExpressionTreeFuncletizer`][effunc]): `(Hash<string>)name` runs the native hash and becomes a
  parameter, or a literal for constants. The engine's hash is not needed in SQL for these.
- **On a column, a `Convert` with a user-defined operator becomes a SQL cast.** EF ignores
  `UnaryExpression.Method` and emits `CAST` whenever the target CLR type has a type mapping in the
  model; otherwise translation fails ([`RelationalSqlTranslatingExpressionVisitor`,
  L1175–L1196][efconv]). `Properties<T>()` configuration gives no CLR-level mapping, so A and B
  throw. `DefaultTypeMapping<T>()` does: it exists for "queries that don't involve any properties
  of this type" ([bulk configuration][efdefault]), and the type mapping source consults it
  ([`RelationalTypeMappingSource`, L344–L347][eftms]). It is also the obvious way to let a
  `DbFunction` return `Hash<T>`, which is how a binding would fall into the trap.
- **Mapping `op_Implicit` itself with `HasDbFunction` does not help on columns**: the conversion is
  a `Convert` node, not a method call, so the `CAST` remains ([L302][L302]).
- **A scalar `DbFunction` needs a return type mapping** or the model fails to validate
  ([`RelationalModelValidator`, L196–L204][efval]). Setting it on the function alone avoids
  `DefaultTypeMapping`:

```csharp
b.HasDbFunction(typeof(FactsSql).GetMethod(nameof(FactsSql.Hash))!)
    .HasName("facts_hash_string")
    .Metadata.TypeMapping = (RelationalTypeMapping)new ByteArrayTypeMapping("BLOB")
        .WithComposedConverter(new HashConverter<string>());
```

### 2.3 Hashing a column in SQL

Both working options rely on a SQL function that the C# binding registers on the host's
connection (`SqliteConnection.CreateFunction("facts_hash_string", …, isDeterministic: true)`,
calling the engine's native hash through the C ABI). SQLite functions are per connection: they
"must be added to each database connection separately" ([create_function][sqfunc]), so the
binding registers them in a connection interceptor.

1. **Explicit**: `e.StudentNameHash == FactsSql.Hash(a.StudentName)` ([L270][L270]).
2. **Rewrite**: an `IQueryExpressionInterceptor` (EF 7+, [what's new in EF 7][ef7int]) replaces
   `Convert(column, Hash<T>.op_Implicit)` with `FactsSql.Hash(column)`, so the natural
   `e.StudentNameHash == a.StudentName` translates to the function call ([L280][L280]). The
   interceptor runs after parameter extraction ([`QueryCompilationContext`, L206][efqcc]), so
   constants are already hashed and stay literals ([L287][L287]).

Either way the hashed side of the comparison cannot use an index, and the SQL function must hash
exactly like the engine (same type tag and encoding, ADR 0011).

**Recommendation**: ship `Properties<Hash<T>>()` conversions and the function with an explicit type
mapping, never `DefaultTypeMapping<Hash<T>>()`, plus the interceptor, so `hash == column` works
instead of throwing.

### 2.4 Consequence for ADR 0011

ADR 0011 hashes each property "with type and property mixed in". Then one student name hashes
differently in `extraction.student_name` and `assignment.student_name`: the join on two hash
columns (§2.1) never matches, and `implicit operator Hash<T>(T)` cannot compute a hash without
knowing the property. For hash columns to compare across kinds, the stored per-property hash
should mix in the **type only**; the property's identity can enter when the engine combines
property hashes into a projection hash, which is what observations compare. This is a storage
decision for #25.

## 3. Current Facts and the Frontier as Views

### 3.1 SQLite allows it

- "The WITH clause must appear at the beginning of a top-level SELECT statement or at the
  beginning of a subquery" ([WITH, limitations][sqwithlim]). The only placement bans are
  `CREATE TRIGGER` and the second and later members of a compound select.
- `CREATE VIEW … AS select-stmt`, and a `select-stmt` may start with `WITH [RECURSIVE]`
  ([CREATE VIEW][sqview], [SELECT][sqselect]).
- Verified: `WITH RECURSIVE` inside a `FROM` subquery, inside an `IN (…)` subquery and as a view's
  body ([L11][L11]).

### 3.2 The frontier view

The spike's view, simplified: it leaves out never-run jobs, unfinished attempts (ADR 0015),
failures and overridden outputs, which are more `UNION` or `NOT EXISTS` terms of the same shape.

```sql
CREATE VIEW facts_v_frontier AS
WITH RECURSIVE
  live_job(job_id, scope_id, rule, anchor_key) AS (      -- not orphaned: anchor is current
    SELECT j.job_id, j.scope_id, j.rule, j.anchor_key FROM facts_job j
    JOIN facts_v_live_current a
      ON a.scope_id = j.scope_id AND a.kind = j.anchor_kind AND a.key = j.anchor_key),
  stale(job_id) AS (                                     -- observed hash != current hash
    SELECT DISTINCT o.job_id FROM facts_observation o
    JOIN live_job l ON l.job_id = o.job_id
    LEFT JOIN facts_v_live_current c
      ON c.scope_id = o.scope_id AND c.kind = o.kind AND c.key = o.key
    LEFT JOIN facts_projection_hash h
      ON h.version_id = c.version_id AND h.projection = o.projection
    WHERE h.hash IS NOT o.observed_hash),                -- also catches retraction
  downstream(job_id) AS (                                -- potentially affected
    SELECT o.job_id FROM stale s
    JOIN facts_version v ON v.job_id = s.job_id
    JOIN facts_observation o ON o.scope_id = v.scope_id AND o.kind = v.kind AND o.key = v.key
    UNION
    SELECT o.job_id FROM downstream d
    JOIN facts_version v ON v.job_id = d.job_id
    JOIN facts_observation o ON o.scope_id = v.scope_id AND o.kind = v.kind AND o.key = v.key)
SELECT l.job_id, l.scope_id, l.rule, l.anchor_key,
       l.job_id IN (SELECT job_id FROM downstream) AS blocked
FROM live_job l WHERE l.job_id IN (SELECT job_id FROM stale);
```

`facts_v_live_current` is the `UNION ALL` of the per-kind current views. On the sample data (a scan
changed, a scan retracted, two assignments changed) the view yields the extraction job of the
changed scan, its package job as **blocked**, and the other package job; the jobs of the retracted
scan are orphaned and absent ([L21][L21]). The `downstream` CTE alone is the potentially affected
query, computed on request as #6 requires.

### 3.3 EF composes over it

- `ToView("facts_v_frontier")` with `.Where(j => !j.Blocked).OrderBy(j => j.JobId)`
  ([L312][L312]).
- `ToSqlQuery(<CTE text>)` and `FromSqlRaw(<CTE text>)`: EF wraps the text as
  `FROM ( WITH RECURSIVE … ) AS "f"` and appends `WHERE`, `ORDER BY` and `LIMIT`; SQLite accepts
  it ([L347][L347], [L382][L382]). EF documents that it "will treat your SQL as a subquery", which
  must not contain "SQL features that aren't valid in a subquery" ([SQL queries,
  composing][efcompose]). A leading `WITH` is valid there on SQLite; other databases were not
  checked, as the built-in storage is SQLite only.
- One statement joins the frontier, two fact kind views and the host table, filtered on a host
  column ([L331][L331]):

```sql
SELECT "f"."job_id", "f"."blocked", "f0"."image_path", "s"."name", "s"."group"
FROM "facts_v_frontier" AS "f"
INNER JOIN "facts_v_extraction" AS "f0"
  ON "f"."scope_id" = "f0"."scope_id" AND "f"."anchor_key" = "f0"."image_path"
INNER JOIN "facts_v_assignment" AS "f1"
  ON "f0"."scope_id" = "f1"."scope_id" AND "f0"."student_name_hash" = "f1"."student_name_hash"
INNER JOIN "students" AS "s" ON "f1"."student_name" = "s"."name"
WHERE "f"."rule" = 'package' AND "s"."group" = 'IA-2202'
ORDER BY "f"."job_id"
```

### 3.4 Cost: filters do not reach inside a recursive CTE

SQLite never flattens a recursive CTE into the outer query (rule 22: "The subquery may not be a
recursive CTE", [query optimizer, flattening][sqflat]). Pushing `WHERE` terms down into an
unflattened subquery "cannot always be used" ([query optimizer, push-down][sqpush]), and nothing
pushes a filter into the `stale` and `downstream` CTEs that the outer `WHERE` never names. So a
host's `WHERE scope_id = @scope` on the view still computes the frontier of **every scope**, and
each keyset page recomputes it. The spike has four jobs and measures nothing; this follows from the
rules.

Fix: make scope (and optionally rule or kind) a parameter that the engine places inside the CTEs,
exposed as a parameterized source instead of a view:

```csharp
// FactsLib.EntityFrameworkCore; the SQL text comes from the engine through the C ABI.
public static IQueryable<FrontierJob> Frontier(this DbContext db, ScopeId scope) =>
    db.Set<FrontierJob>().FromSqlRaw(
        FactsEngine.FrontierSql, new SqliteParameter("$scope", scope.Value));
```

`FromSql` results compose like the view (§3.3). A plain view stays useful for small databases and
for non-C# tools.

### 3.5 Keyset-paged chunks

EF translates keyset paging directly: `.Where(j => j.JobId > after).OrderBy(j => j.JobId).Take(2)`
becomes `WHERE "f"."job_id" > @after ORDER BY "f"."job_id" LIMIT @p`, and three pages walked the
frontier ([L319][L319]). These are EF-materialized objects, not the engine's generation-guarded
native chunk buffers from #7; the two paths coexist. Given §3.4, a host that pages a large frontier
through EF should use the scoped source, or fetch job keys once (8 bytes per job id) and page
through the engine.

## 4. Libraries That Remap Computed Members

- **[EntityFrameworkCore.Projectables][proj] 6.0.6** (supports EF Core 10): "a Roslyn source
  generator that emits companion `Expression<TDelegate>` trees for each `[Projectable]` member at
  compile time, and a runtime interceptor that walks your LINQ queries and substitutes those
  expressions before EF Core translates them to SQL" ([README][projreadme]). In the spike,
  `[Projectable] bool HasStudent(string name) => StudentNameHash == name;` translated
  ([L248][L248]). It cannot hash a column: the body ends in native code.
- **[DelegateDecompiler][dd] 0.35.3**: decompiles the IL of `[Computed]` members into expressions
  at query time, or for every EF Core 5+ query with `options.AddDelegateDecompiler()`
  ([README][ddreadme]). Same reach as Projectables, by IL instead of source. Decompiling
  `op_Implicit` would inline the managed side of the hash call, which does not translate.
- **[LINQKit][lk]**: `AsExpandable()` and `Invoke()` splice `Expression<…>` variables into a query
  ([README][lk]). It composes predicates a host already writes as expressions.

All three inline C# that **already** translates. The `T → Hash<T>` problem needs a mapping to a SQL
function: EF's own `HasDbFunction`, plus an `IQueryExpressionInterceptor` for the natural syntax,
the same kind of query-tree hook Projectables installs. FactsLib needs none of these libraries;
hosts may add any of them.

## 5. Schema as Public API

### 5.1 A model builder extension, not shipped migrations

The engine owns its DDL: the built-in storage is Rust (ADR 0001, 0008), creates and upgrades its
`facts_` tables from `facts_meta` (#7), and generates per-kind tables and views from the host's
declarations at run time. EF migrations cannot express declaration-driven DDL and would duplicate
the Rust path; if some were shipped, they would need their own history table
([`MigrationsHistoryTable`][efhist]) to stay out of the host's. So the package maps instead:

```csharp
protected override void ConfigureConventions(ModelConfigurationBuilder c) =>
    c.AddFactsLib();            // Properties<Hash<T>>() conversions, no DefaultTypeMapping

protected override void OnModelCreating(ModelBuilder b) =>
    b.ApplyFactsLib(facts =>
    {
        facts.Kind<Extraction>(); // keyless, ToView("facts_v_extraction"), column names
        facts.Kind<Assignment>();
        // also maps FrontierJob and PotentiallyAffectedJob (keyless) and the
        // FactsSql.Hash* functions with explicit type mappings
    });

protected override void OnConfiguring(DbContextOptionsBuilder o) =>
    o.AddFactsLib(engine);      // hash functions on each connection, op_Implicit interceptor,
                                // schema version check on the first connection
```

A POCO fact kind with a property that opts out of storage (a `string` in the POCO, only a hash in
the view) needs either a generated row type, or that property ignored and a shadow `Hash<T>`
property read with `EF.Property`. Which one is a binding design question.

### 5.2 Host migrations never touch engine objects

- Views mapped with `ToView` are never created: "EF will assume that the referenced view already
  exists in the database, it will not create it automatically in a migration"
  ([entity types, view mapping][efviewmap]).
- Tables mapped directly use `ToTable("facts_…", t => t.ExcludeFromMigrations())`: the entity "is
  still included in the model and can be used normally" ([excluding from migrations][efexclude]).
- In the spike, the migration differ that `migrations add` uses produced only `CreateTable
  students` for a model that also maps `facts_current` (excluded) and two views, and
  `GenerateCreateScript()` matched ([L442][L442]).
- Only views should be mapped; the tables stay private, so the engine can change them freely.

### 5.3 Schema version check

The package is built against one version of the view contract. On the first connection,
`AddFactsLib` reads `facts_meta.schema_version` and fails fast on a mismatch. The spike reads it
with `Database.SqlQuery<string>` ([L452][L452]); scalar queries need the column named `Value`
([SQL queries, scalar types][efscalar]). Per-kind views also depend on the host's declarations, so
the check compares the declared kinds and properties with the engine's record too.

### 5.4 One SQLite library per process

The Rust core opens the file with its own SQLite build, while Microsoft.Data.Sqlite brings
`SQLitePCLRaw.bundle_e_sqlite3` by default ([custom SQLite versions][msbundles]). Two copies of
SQLite in one process on one file risk corruption: "A close() operation on one connection might
unknowingly clear the locks on a different database connection, leading to database corruption"
([how to corrupt, §2.3][sqcorrupt]). The C# package must point Microsoft.Data.Sqlite at the
engine's SQLite (the native library exports `sqlite3_*`, loaded with
`SQLite3Provider_dynamic_cdecl`, [use the dynamic provider][msdynamic]), or the engine must link
the same `e_sqlite3`. This holds for any .NET host that opens the engine's file, EF or not. In WAL
mode the host's reads and the engine's flushes do not block each other ([WAL][sqwal]).

## 6. Comparison With the Alternatives

**EF over engine views.** The host composes LINQ over `facts_v_*` and its own tables.

- One round trip; typed for the host; host tables must live in the same database file.
- Engine work: views, the hash function, the EF package.
- Not available to custom storage; non-C# hosts get the views only (§7).
- Running jobs still goes through the engine, so the selected jobs return to it as keys.

**Host SQL as a subquery.** The host passes SQL text (`SELECT key FROM …`) that the engine splices
into its own query, as in `… AND anchor_key IN (<host sql>)`.

- One round trip, and the engine runs it, so native chunk buffers and attempt starts apply.
- Untyped strings with an injection surface; host tables must be reachable from the engine's
  connection. EF does not help produce them: `ToQueryString()` is a debugging aid, and on SQLite
  it emits `.param set` lines rather than a bindable statement ([L322][L322]).
- SQL storage of the same dialect only.

**Key lists (v1 baseline).** The host computes keys however it likes and passes them.

- Two round trips (host query, then engine calls per chunk); keys cost 8 bytes per job id.
- Host data can live anywhere: another database, a file, memory.
- Works for every storage and every host.

Key lists remain necessary with EF: starting attempts (ADR 0015) and running jobs go through the
engine. EF composition shrinks what the engine's own filter language (#18) must cover to what the
engine needs internally: scope, kind, rule, blocked and failed options, key lists. Host-specific
narrowing (by host table, by property predicate, "this student group only") moves to EF for SQL
hosts and to key lists for the rest.

## 7. Custom C# Storage and Non-C# Hosts

- **Custom C# storage** (ADR 0008; the host implements storage, perhaps over its own EF model or
  another database): the host owns the schema and can expose whatever it likes, but FactsLib cannot
  generate views for an arbitrary backend. At most the storage interface gains an optional
  `IQueryable` source per named query, implemented by the host. Key lists and named queries work as
  for any host.
- **Non-C# hosts** (Rust later, others through the C ABI): the views are plain SQL in the database
  file, so any SQLite client can read and join them (rusqlite, Python's `sqlite3`, a reporting
  tool). Only the EF package (types, interceptor, model extension) is C#-specific. To compare with
  hash columns they register the hash SQL function on their own connection through the ABI, and
  the single-SQLite rule (§5.4) applies when they run in the same process.

---

[i1]: https://github.com/AntonC9018/FactsLib/issues/1
[i6]: https://github.com/AntonC9018/FactsLib/issues/6
[i7]: https://github.com/AntonC9018/FactsLib/issues/7
[i11]: https://github.com/AntonC9018/FactsLib/issues/11
[i18]: https://github.com/AntonC9018/FactsLib/issues/18
[i30]: https://github.com/AntonC9018/FactsLib/issues/30

[spike]: ef-core-exposure/spike/
[prog]: ef-core-exposure/spike/Program.cs
[out]: ef-core-exposure/spike/output.txt
[L11]: ef-core-exposure/spike/output.txt#L11
[L21]: ef-core-exposure/spike/output.txt#L21
[L28]: ef-core-exposure/spike/output.txt#L28
[L36]: ef-core-exposure/spike/output.txt#L36
[L42]: ef-core-exposure/spike/output.txt#L42
[L48]: ef-core-exposure/spike/output.txt#L48
[L56]: ef-core-exposure/spike/output.txt#L56
[L72]: ef-core-exposure/spike/output.txt#L72
[L85]: ef-core-exposure/spike/output.txt#L85
[L88]: ef-core-exposure/spike/output.txt#L88
[L221]: ef-core-exposure/spike/output.txt#L221
[L228]: ef-core-exposure/spike/output.txt#L228
[L241]: ef-core-exposure/spike/output.txt#L241
[L248]: ef-core-exposure/spike/output.txt#L248
[L270]: ef-core-exposure/spike/output.txt#L270
[L280]: ef-core-exposure/spike/output.txt#L280
[L287]: ef-core-exposure/spike/output.txt#L287
[L296]: ef-core-exposure/spike/output.txt#L296
[L302]: ef-core-exposure/spike/output.txt#L302
[L312]: ef-core-exposure/spike/output.txt#L312
[L319]: ef-core-exposure/spike/output.txt#L319
[L322]: ef-core-exposure/spike/output.txt#L322
[L331]: ef-core-exposure/spike/output.txt#L331
[L341]: ef-core-exposure/spike/output.txt#L341
[L347]: ef-core-exposure/spike/output.txt#L347
[L382]: ef-core-exposure/spike/output.txt#L382
[L420]: ef-core-exposure/spike/output.txt#L420
[L432]: ef-core-exposure/spike/output.txt#L432
[L442]: ef-core-exposure/spike/output.txt#L442
[L452]: ef-core-exposure/spike/output.txt#L452
[L466]: ef-core-exposure/spike/output.txt#L466

[ef]: https://github.com/dotnet/efcore/tree/39e202b6b11e054eb77cb36e1a78a07aa51eded3
[efbin]: https://github.com/dotnet/efcore/blob/39e202b6b11e054eb77cb36e1a78a07aa51eded3/src/EFCore.Relational/Query/RelationalSqlTranslatingExpressionVisitor.cs#L305-L316
[efconv]: https://github.com/dotnet/efcore/blob/39e202b6b11e054eb77cb36e1a78a07aa51eded3/src/EFCore.Relational/Query/RelationalSqlTranslatingExpressionVisitor.cs#L1175-L1196
[efqc]: https://github.com/dotnet/efcore/blob/39e202b6b11e054eb77cb36e1a78a07aa51eded3/src/EFCore/Query/Internal/QueryCompiler.cs#L76
[effunc]: https://github.com/dotnet/efcore/blob/39e202b6b11e054eb77cb36e1a78a07aa51eded3/src/EFCore/Query/Internal/ExpressionTreeFuncletizer.cs
[efqcc]: https://github.com/dotnet/efcore/blob/39e202b6b11e054eb77cb36e1a78a07aa51eded3/src/EFCore/Query/QueryCompilationContext.cs#L206
[eftms]: https://github.com/dotnet/efcore/blob/39e202b6b11e054eb77cb36e1a78a07aa51eded3/src/EFCore.Relational/Storage/RelationalTypeMappingSource.cs#L344-L347
[efval]: https://github.com/dotnet/efcore/blob/39e202b6b11e054eb77cb36e1a78a07aa51eded3/src/EFCore.Relational/Infrastructure/RelationalModelValidator.cs#L196-L204

[efkeyless]: https://learn.microsoft.com/en-us/ef/core/modeling/keyless-entity-types#keyless-entity-types-characteristics
[efshared]: https://learn.microsoft.com/en-us/ef/core/modeling/entity-types#shared-type-entity-types
[efviewmap]: https://learn.microsoft.com/en-us/ef/core/modeling/entity-types#view-mapping
[efexclude]: https://learn.microsoft.com/en-us/ef/core/modeling/entity-types#excluding-from-migrations
[efcompose]: https://learn.microsoft.com/en-us/ef/core/querying/sql-queries#composing-with-linq
[efscalar]: https://learn.microsoft.com/en-us/ef/core/querying/sql-queries#querying-scalar-non-entity-types
[efdefault]: https://learn.microsoft.com/en-us/ef/core/modeling/bulk-configuration#default-type-mapping
[ef7int]: https://learn.microsoft.com/en-us/ef/core/what-is-new/ef-core-7.0/whatsnew#linq-expression-tree-interception
[ef8json]: https://learn.microsoft.com/en-us/ef/core/what-is-new/ef-core-8.0/whatsnew#json-columns-for-sqlite
[efhist]: https://learn.microsoft.com/en-us/ef/core/managing-schemas/migrations/history-table
[msbundles]: https://learn.microsoft.com/en-us/dotnet/standard/data/sqlite/custom-versions#bundles
[msdynamic]: https://learn.microsoft.com/en-us/dotnet/standard/data/sqlite/custom-versions#use-the-dynamic-provider

[sqwithlim]: https://www.sqlite.org/lang_with.html#limitations_and_caveats
[sqview]: https://www.sqlite.org/lang_createview.html
[sqselect]: https://www.sqlite.org/lang_select.html
[sqflat]: https://www.sqlite.org/optoverview.html#subquery_flattening
[sqpush]: https://www.sqlite.org/optoverview.html#the_predicate_push_down_optimization
[sqfunc]: https://www.sqlite.org/c3ref/create_function.html
[sqcorrupt]: https://www.sqlite.org/howtocorrupt.html#multiple_copies_of_sqlite_linked_into_the_same_application
[sqwal]: https://www.sqlite.org/wal.html

[proj]: https://github.com/EFNext/EntityFrameworkCore.Projectables/tree/v6.0.6
[projreadme]: https://github.com/EFNext/EntityFrameworkCore.Projectables/blob/v6.0.6/README.md
[dd]: https://github.com/hazzik/DelegateDecompiler/tree/0.35.3
[ddreadme]: https://github.com/hazzik/DelegateDecompiler/blob/0.35.3/README.md
[lk]: https://github.com/scottksmith95/LINQKit/blob/master/README.md
