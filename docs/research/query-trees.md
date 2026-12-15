# Portable Query Trees and Multi-Dialect SQL Generation for Custom Storage

Research note for Idea Issue #32. Context: FactsLib has a Rust core exposed over a C ABI with a C#
binding, built-in SQLite storage, and host-supplied custom storage (for example, C# over
PostgreSQL or SQL Server, possibly via EF Core). In v1, custom storage implements simple batched
row operations; later, the engine needs to push down query trees covering joins, filters
(`==`, `&&`, `||`), ordering, limits, keyset paging, simple grouped aggregates (`MAX` per group),
and `EXISTS` / `NOT EXISTS`, while also generating SQLite SQL for its own built-in storage.

---

## Short Answer

No single off-the-shelf library solves both sides (Rust query tree + C# EF Core/DB execution)
without glue code, because Rust and .NET have no shared query-AST runtime. Two viable
architectures emerge from existing tools:

1. **Render parameterized dialect SQL in Rust (`sea-query` or `datafusion-sql` unparser) and have
   C# execute SQL.** This eliminates query-tree translation on the C# side entirely: the host
   executes `(sql, params)` via `DbCommand` or EF Core `Database.SqlQueryRaw`. Open-source
   [`sea-query`][sea-query] (`1.0.0`, MIT/Apache-2.0) is lightweight and covers SQLite and
   PostgreSQL out of the box, though MS SQL Server (`sea-query-x`) is proprietary and requires a
   small custom `QueryBuilder` implementation. [`datafusion-sql`][datafusion-sql] (`56.0.0`,
   Apache-2.0) includes an `Unparser` with built-in SQLite, PostgreSQL, and MS SQL dialects, at
   the cost of pulling in Apache Arrow and DataFusion's expression crates.
2. **Pass [Substrait][substrait] Protobuf plans across the C ABI.** Substrait (`v0.108.0` spec,
   Apache-2.0) covers every required operation and has official Rust ([`substrait`][substrait-rs]
   `0.66.1`) and C# ([`Substrait.Net.Protobuf`][substrait-cs] `0.107.0`) packages. However,
   `Substrait.Net` only provides Protobuf models and extension definitions: the C# host (or
   FactsLib's C# binding) must still write a visitor that translates Substrait `Rel` nodes into
   either [SqlKata][sqlkata] (`4.0.1`, MIT) queries or EF Core LINQ `Expression` trees.

---

## Required Operations Matrix

| Library / Format | Joins | `==` / `&&` / `||` | Order / Limit | Keyset Paging | `GROUP BY` + `MAX` | `EXISTS` / `NOT EXISTS` |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **Substrait** (`v0.108.0`) | `JoinRel` | Scalar fns | `SortRel` / `FetchRel` | `SortRel` + `FilterRel` + `FetchRel` | `AggregateRel` | `SetPredicate` (+ `not`) |
| **SeaQuery** (`1.0.0`) | `join`, `left_join` | `Cond::all/any` | `order_by` / `limit` | Expanded `OR`/`AND` (or `Expr::tuple`) | `group_by` + `Func::max` | `Expr::exists` / `not_exists` |
| **`sqlparser-rs`** (`0.64.0`) | AST nodes | AST nodes | AST nodes | AST nodes | AST nodes | AST nodes |
| **DataFusion `Unparser`** (`56.0.0`) | `LogicalPlan::Join` | `Expr` | `Sort` / `Limit` | `Sort` + `Filter` + `Limit` | `Aggregate` | `Expr::Exists` |
| **SqlKata** (`4.0.1`, C#) | `Join`, `LeftJoin` | `Where` / `OrWhere` | `OrderBy` / `Take` | Nested `Where` / `OrWhere` | `GroupBy` + raw/agg | `WhereExists` / `WhereNotExists` |
| **EF Core LINQ** (`Expression`) | `Queryable.Join` | `Expression.Equal/AndAlso/OrElse` | `OrderBy` / `Take` | Nested `OrElse`/`AndAlso` | `GroupBy` + `Max` | `.Any()` / `!.Any()` |

---

## 1. Substrait

**Overview.** [Substrait][substrait] is an Apache-2.0 cross-language intermediate representation
for relational algebra, serialized via Protocol Buffers (`proto3`) with YAML-defined standard
function extensions. The spec is pre-1.0 (`v0.108.0` on [GitHub][substrait-gh]), where minor
versions may introduce breaking changes.

**Rust and .NET support.**
- **Rust:** [`substrait`][substrait-rs] (`0.66.1` on docs.rs; [`substrait-rs`][substrait-rs-gh]
  `v0.65.0`, Apache-2.0) generates `prost` structs (`Plan`, `Rel`, expressions) and optional
  `pbjson` JSON serialization (`serde` feature). [`datafusion-substrait`][df-substrait] (`56.0.0`,
  Apache-2.0) converts between DataFusion `LogicalPlan`s and Substrait `Plan`s.
- **C# / .NET:** [`substrait-io/substrait-csharp`][substrait-cs] publishes
  `Substrait.Net.Protobuf`, `Substrait.Net.Extensions`, and `Substrait.Net.Antlr` on NuGet
  (tracking spec `v0.107.0`). They provide generated C# Protobuf classes, embedded extension YAML
  schemas, and ANTLR text tooling, with no external `protoc` dependency.

**Operation coverage.** Substrait's `algebra.proto` covers all seven requirements:
- **Joins:** `JoinRel` (inner, left/right/full outer, semi, anti) with join `expression` and
  `post_join_filter`.
- **Filters (`==`, `&&`, `||`):** `FilterRel` with scalar functions (`equal`, `and`, `or`) from
  standard extension YAML files.
- **Ordering and limits:** `SortRel` (sort fields, direction, null ordering) and `FetchRel`
  (`offset`, `count`).
- **Keyset paging:** Expressed compositionally as `SortRel` + `FilterRel` (e.g.
  `(a > k1) || (a == k1 && b > k2)`) + `FetchRel`.
- **Aggregates:** `AggregateRel` with `groupings` and `measures` (e.g. `max`).
- **`EXISTS` / `NOT EXISTS`:** `Subquery.SetPredicate` with `PREDICATE_OP_EXISTS` over a child
  `Rel`; `NOT EXISTS` wraps `SetPredicate` in the boolean `not` function.

**C ABI serialization.** `Plan::encode_to_vec()` produces a compact Protobuf byte buffer that
crosses the C ABI as `(const uint8_t* ptr, size_t len)` and decodes in C# with
`Plan.Parser.ParseFrom(ReadOnlySpan<byte>)`.

**What the C# implementer still has to write.** `Substrait.Net` has **no** query executor, SQL
compiler, or LINQ translator. The C# side must implement a `Plan` walker that:
1. Resolves function anchors (`function_reference` integers mapped to YAML URIs/names like
   `equal`, `and`, `or`, `max`).
2. Maps `ReadRel` named tables and positional column indices (`FieldReference` struct offsets) to
   host tables/entities.
3. Translates `Rel` nodes into SQL (e.g. via SqlKata) or EF Core LINQ `Expression` trees.

---

## 2. Rust SQL Builders and Multi-Dialect ASTs

**Key architectural question:** *Could the engine render SQL in the custom storage's declared
dialect so the C# side only executes SQL?*

**Yes, if custom storage is SQL-backed** (PostgreSQL, SQL Server, SQLite, MySQL). The custom
storage registers its SQL dialect and parameter-placeholder style; the Rust engine renders
`(sql_utf8, typed_params[])` across the C ABI; C# executes the statement via `DbCommand` or EF
Core `Database.SqlQueryRaw` / `FromSqlRaw`. This completely eliminates query-tree translation in
C#. Caveats:
- Non-SQL backends (in-memory, REST, document stores) cannot consume SQL.
- The engine must know the storage's table/view/column names (or receive a naming map).
- Keyset paging should be rendered as expanded `(a > @1) OR (a = @1 AND b > @2)` rather than
  tuple comparisons `(a, b) > (@1, @2)`, because SQL Server T-SQL does not support row-value
  comparisons.

### SeaQuery (`sea-query`)

- **Version & license:** [`1.0.0`][sea-query] (dual MIT / Apache-2.0, `#![forbid(unsafe_code)]`,
  maintained by SeaQL).
- **Operations:** Covers `join` / `left_join`, `Cond::all()` / `Cond::any()` with `eq()`,
  `order_by()`, `limit()` / `offset()`, `group_by()` + `Func::max()`, `Expr::exists()` /
  `Expr::not_exists()`, and `Expr::tuple()`.
- **Dialects:** Open-source `sea-query` ships `SqliteQueryBuilder`, `PostgresQueryBuilder`, and
  `MysqlQueryBuilder`. Calling `.build(builder)` returns `(String, Values)` with dialect-native
  placeholders (`?` vs `$1`) and identifier quoting.
- **Gap:** **MS SQL Server is not in open-source `sea-query`**; SeaQL gates MSSQL support in the
  commercial `sea-query-x` / SeaORM X package. Supporting SQL Server in FactsLib with `sea-query`
  requires implementing `sea_query::QueryBuilder` for T-SQL (`TOP` / `OFFSET ... FETCH NEXT`,
  `[ident]` quoting, `@p1` placeholders) or writing a thin SQL renderer for the ~7 operations.

### `sqlparser-rs` (`sqlparser`)

- **Version & license:** [`0.64.0`][sqlparser] (Apache-2.0, `apache/datafusion-sqlparser-rs`).
- **Capabilities & gap:** `sqlparser` is a SQL **parser** with a shared AST (`Statement`,
  `Query`, `Expr`) that implements `Display` (`to_string()`). While you can construct AST nodes
  programmatically and print them, `Display` does **not** translate between dialects: it prints
  the AST nodes you constructed (e.g. `LIMIT` stays `LIMIT`, `quote_style` stays whatever each
  `Ident` holds). Using `sqlparser` alone still requires FactsLib to build dialect-specific AST
  variants.

### DataFusion `datafusion-sql` `Unparser`

- **Version & license:** [`56.0.0`][datafusion-sql] (Apache-2.0).
- **Capabilities:** `datafusion_sql::unparser::Unparser` converts `datafusion_expr::LogicalPlan`
  and `Expr` (joins, boolean filters, sort, limit, aggregates, `Exists` subqueries) into
  `sqlparser::ast::Statement` using a `Dialect` trait with built-in **`SQLiteDialect`**,
  **`PostgreSqlDialect`**, **`MsSqlDialect`**, `MySqlDialect`, and others. It handles identifier
  quoting, type casts, and dialect-specific syntax.
- **Trade-off:** `datafusion-sql` depends on `arrow`, `arrow-schema`, `datafusion-common`,
  `datafusion-expr`, `datafusion-functions-nested`, `sqlparser`, `bigdecimal`, `chrono`, and
  `regex`. That is a substantial compile-time and binary-size footprint for an embedded Rust C ABI
  library if DataFusion is not otherwise used.

---

## 3. C# Side: Translating to EF Core, SqlKata, and Alternatives

### Translating a Tree to EF Core LINQ Expression Trees

EF Core translates `IQueryable<T>` expression trees (`System.Linq.Expressions.Expression`) into
dialect-specific SQL for PostgreSQL (`Npgsql.EntityFrameworkCore.PostgreSQL`), SQL Server, and
SQLite.
- **Coverage:** Every required operation maps to standard LINQ methods: `Queryable.Join`,
  `Where` (`Equal`, `AndAlso`, `OrElse`), `OrderBy` / `ThenBy`, `Take`, `GroupBy` + `Max`, and
  `Queryable.Any()` / `!Queryable.Any()` (which EF Core translates to `EXISTS` / `NOT EXISTS`).
- **What the C# implementer must write:** A recursive translator from the portable tree (e.g.
  Substrait `Plan`) to `Expression` trees. This is non-trivial: it requires managing
  `ParameterExpression` scopes for correlated `EXISTS` subqueries, dynamically projecting join
  and `GROUP BY` results (e.g. via `ValueTuple` or `EF.Property<T>`), and avoiding EF Core
  translation pitfalls (such as custom value-converter comparisons documented in
  [`ef-core-exposure.md`][ef-core-exp]).

### SqlKata (`sqlkata/querybuilder`)

- **Version & license:** [`4.0.1`][sqlkata] (MIT, active NuGet package).
- **Coverage & dialects:** Fluent C# builder with built-in compilers for **SQL Server** (including
  legacy pagination), **PostgreSQL**, **SQLite**, **MySQL**, **Oracle**, and **Firebird**.
  Covers `Join`/`LeftJoin`, `Where`/`OrWhere`/nested predicates, `OrderBy`/`OrderByDesc`,
  `Take`/`Limit`, `GroupBy` + aggregates, and `WhereExists`/`WhereNotExists`. Calling
  `compiler.Compile(query)` yields `(string Sql, List<object> Bindings)`.
- **Gap:** SqlKata has **no** built-in JSON/Protobuf deserializer or portable wire format. If Rust
  sends a Substrait plan (or custom AST), C# still needs a walker that constructs SqlKata `Query`
  objects—though that walker is substantially simpler than building EF Core `Expression` trees.

### linq2db (`linq2db/linq2db`)

- **Version & license:** [`6.6.0`][linq2db] (MIT).
- **Capabilities & gap:** `linq2db` is a LINQ-to-SQL ORM (`IQueryable`) with an internal SQL AST
  (`SqlStatement` / `SqlSelectStatement`, interceptable via `DataConnection.ProcessQuery`). Like EF
  Core, it does not consume Substrait or a portable wire tree; it expects C# LINQ expressions or
  its own internal AST.

### Other C# Libraries (`System.Linq.Dynamic.Core`, `Gridify`, `Sieve`)

- [`System.Linq.Dynamic.Core`][dyn-linq] (`1.8.0`, Apache-2.0): Parses dynamic LINQ strings
  (`.Where(...)`, `.Join(...)`, `.GroupBy(...)`, `.Max(...)`, `.Any(...)`) into `Expression` trees
  for EF Core. However, it consumes a **string DSL** rather than a structured tree; generating
  dynamic LINQ strings in Rust reintroduces quoting/escaping concerns.
- **`Gridify` / `Sieve`:** Designed for REST API filtering, sorting, and paging over a single
  entity. Neither supports general multi-table `JOIN`s or arbitrary `GROUP BY` + `MAX`.

---

## 4. Apache DataFusion and Arrow Options

Using `datafusion-expr` (`LogicalPlan`) as the internal query tree gives FactsLib a battle-tested
relational algebra that can both unparse to SQLite/Postgres/MSSQL via `datafusion-sql` and
export to Substrait via `datafusion-substrait`. Arrow Flight SQL and ADBC solve transport/driver
abstraction for Arrow record batches rather than query-tree representation across an in-process
C ABI. For a lightweight embedded Rust library, DataFusion + Arrow is likely heavier than
necessary unless FactsLib also adopts Arrow for result batches.

---

## Recommendation and Trade-offs

1. **If custom storage is SQL-backed (the primary target: PostgreSQL, SQL Server, SQLite):**
   Have the Rust engine **render parameterized dialect SQL** across the C ABI using **`sea-query`
   `1.0.0`** (MIT/Apache-2.0), plus a small custom `sea_query::QueryBuilder` implementation for
   SQL Server (`TOP`/`OFFSET FETCH`, `[ident]`, `@p1`)—or a small internal SQL renderer for the ~7
   operations if avoiding even that gap. C# hosts then only execute `(sql, params)` via
   `DbCommand` or EF Core `Database.SqlQueryRaw`, with zero query-tree translation in C#.
   *Alternative:* If Arrow/DataFusion binary size is acceptable, `datafusion-sql` `Unparser`
   supports SQLite, PostgreSQL, and MS SQL out of the box.
2. **If custom storage must stay backend-agnostic (supporting non-SQL stores or pure EF Core
   LINQ):** Use **Substrait** (`substrait` `0.66.1` in Rust, `Substrait.Net.Protobuf` in C#,
   Apache-2.0) over the C ABI. It avoids inventing a home-made tree and covers every required
   operation, at the cost of writing a Substrait-to-SqlKata or Substrait-to-LINQ-`Expression`
   translator on the C# side.

---

[substrait]: https://substrait.io/
[substrait-gh]: https://github.com/substrait-io/substrait
[substrait-rs]: https://docs.rs/substrait/
[substrait-rs-gh]: https://github.com/substrait-io/substrait-rs
[substrait-cs]: https://github.com/substrait-io/substrait-csharp
[df-substrait]: https://crates.io/crates/datafusion-substrait
[sea-query]: https://crates.io/crates/sea-query
[sqlparser]: https://crates.io/crates/sqlparser
[datafusion-sql]: https://crates.io/crates/datafusion-sql
[sqlkata]: https://github.com/sqlkata/querybuilder
[linq2db]: https://github.com/linq2db/linq2db
[dyn-linq]: https://github.com/zzzprojects/System.Linq.Dynamic.Core
[ef-core-exp]: https://github.com/Anton-123/FactsLib/blob/research/ef-core-exposure/docs/research/ef-core-exposure.md
