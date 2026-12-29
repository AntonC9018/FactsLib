# 19. Storage

Everything is in one SQLite database, plus a folder next to it for files and locks. Both must be
on a local disk.

```text
theses.db
theses.db.facts/
    facts-files-id                      the same random id as in the database
    attempts/<attempt>/<index>_<name>   files that a job wrote
    manual/<change set>/<index>_<name>  files of manual entries
    locks/<partition>                   held while a run of the partition is open
    locks/manual-<change set>           held while a change set with files is open
```

The files, but not the locks, can be [in another folder](09-files.md#where-the-files-are). A copy of
the database needs a copy of the files too.

## Tables

```mermaid
erDiagram
    PARTITION ||--o{ FACT_VERSION : has
    PARTITION ||--o{ RUN : has
    RUN ||--o{ ATTEMPT : has
    ATTEMPT ||--o{ OBSERVATION : "read"
    OBSERVATION }o--o| FACT_VERSION : "points to"
    ATTEMPT |o--o{ FACT_VERSION : made
```

| Table | Rows |
| --- | --- |
| One for each fact kind | A row for each version: the fingerprint of each property, and long values in full |
| Attempts, shared by all rules | A row for each try of a job |
| Observations, shared by all rules | A row for each fact an attempt read |
| Searches and their values, shared by all rules | A row for each lookup of an attempt with its outcome, and one for each value it searched for |
| Runs, partitions, rerun requests | |
| Declarations and marks | See chapters [17](17-changing-declarations.md) and [18](18-damaged-data.md) |

- The names of all tables, views and indexes start with `facts_`. Everything else in the database is
  yours, and the engine ignores it.
- There is no table of jobs. A job is a rule and the id of its anchor fact, which stays the same
  when the fact gets new versions. For a rule without an anchor, the id of the partition takes its
  place.
- One counter numbers the versions of all kinds and the partitions, so an id is unique in the
  database.
- A derived fact's row names its job, or none if it was entered by hand.
- Unique indexes allow one current row for each fact and job, and one manual entry for each fact.
- Each combination of properties that a lookup searches by has an index. A pick then compares all
  facts that match.

## Reading the tables yourself

Use the view of each kind that shows its current facts. It leaves out orphans and picks the version
that counts. The "current" column of the table alone does not. EF Core can map the tables and
views.

To see how the engine decides which version counts, read the SQL of a view. Its queries for your own
declarations are written the same way:

```sql
WITH
k0_Scan AS (...),       -- the saved versions of each scan, and their place in the order
k1_Page AS (...),       -- the same for pages: a page made from a scan that is gone has no place
counted AS (...)        -- each page, with the one version that comes first
SELECT ...
```

The hints `MATERIALIZED` and `NOT MATERIALIZED` in front of the steps only make them faster. The view
of a kind that no rule makes has no steps.

The tool you read the database with needs SQLite 3.35 or newer. An older one cannot open the database
at all, since SQLite reads all views first.

A view follows the anchors above its kind. `Migrate` refuses declarations for which that takes more
than 15 steps, such as a chain of 16 rules in which each reads what the one before it made. Rules
that make the same kind from the same kind of anchor count once. If a kind can be made from several
kinds of anchors, the steps of all these ways add up.

You may add your own indexes to the engine's tables, if their names do not start with `facts_`. For
filters in `QueryCurrent`, a kind can also declare indexed properties. Without an index, a filter
reads all current facts of the kind in the partition.

Never write to these tables.

## Transactions

The engine opens its own connections and does not take part in your transactions. Your rows and
facts therefore cannot be saved together. If data must agree with the facts, make it a fact.

A run keeps no transaction open between calls, so other readers are not held up.

## One copy of SQLite

Two copies of SQLite in one process can undo each other's locks on the same file. The C# package
therefore loads the engine into the SQLite that .NET already uses. Elsewhere, the engine uses its
own copy unless the host supplies one. The first choice stays for the rest of the process: the
engine refuses any other copy. It needs SQLite 3.55.0 or later. Microsoft.Data.Sqlite 11.0.1 brings
an older one, so a C# program also references the NuGet package `SQLite` 3.55.0.

A host's SQLite that is too old is refused. That stays for the rest of the process too, even if a
newer one is offered later: replace the SQLite and restart.

The engine cannot see other copies of SQLite, nor those used by a second copy of its own library. A
process must therefore load only one copy of the engine, and open a database only with the SQLite
that the engine uses.

## Growth

V1 never deletes old versions, only their files ([chapter 9](09-files.md)).

Next: [Declaring by hand](20-declaring-by-hand.md)
