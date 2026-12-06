# Can Dagster, DVC, or CocoIndex Cover FactsLib's Requirements?

Research note for [Issue #19: Can Dagster, DVC, or CocoIndex cover FactsLib's requirements?](https://github.com/AntonC9018/FactsLib/issues/19) on the [Wayfinder map](https://github.com/AntonC9018/FactsLib/issues/1).

This note checks whether an existing engine that persists provenance and staleness could be adopted
or embedded instead of building FactsLib's core. It reads each engine's source and official docs at
a pinned tag, runs a reduced version of the thesis/PDF/ZIP scenario against each (so the claims
that matter are observed, not inferred), and maps the result onto ADRs
[0001](../adr/0001-rust-core-with-c-abi.md)–[0010](../adr/0010-explicit-cancellation-tokens.md) and
the open areas of the map. The algorithm survey ([#2](https://github.com/AntonC9018/FactsLib/issues/2))
and the scenario audit ([#3](https://github.com/AntonC9018/FactsLib/issues/3)) are not repeated.

**Pinned versions** (all links below use these):

| Engine | Version | Commit | License |
| :--- | :--- | :--- | :--- |
| [Dagster](https://github.com/dagster-io/dagster/tree/1.13.32) | 1.13.32 (2026-12-04) | `0e2eea8` | [Apache-2.0](https://github.com/dagster-io/dagster/blob/1.13.32/LICENSE) |
| [DVC](https://github.com/iterative/dvc/tree/3.67.1) (+ [docs repo](https://github.com/iterative/dvc.org/tree/e1ba40dabde0ca6e9a8b192b304ff97a586ae4bf) `e1ba40d`) | 3.67.1 (2026-03-31) | `356dfa0` | [Apache-2.0](https://github.com/iterative/dvc/blob/3.67.1/LICENSE) |
| [CocoIndex](https://github.com/cocoindex-io/cocoindex/tree/v1.3.1) | 1.3.1 (2026-11-27) | `fcab2e1` | [Apache-2.0](https://github.com/cocoindex-io/cocoindex/blob/v1.3.1/LICENSE) |
| [Pathway](https://github.com/pathwaycom/pathway/tree/v0.32.1) (sibling note) | 0.32.1 (2026-08-01) | `7af6587` | [BSL 1.1](https://github.com/pathwaycom/pathway/blob/v0.32.1/LICENSE.txt) |

---

## Executive Summary

**None of the three can be adopted, and none can be embedded as FactsLib's core.** Each is a good
engine for the problem it was built for, but each makes the decision FactsLib's ADRs reject, and
none offers the pieces ADRs 0001, 0006, 0007 and 0008 require.

| Engine | Verdict | The blocking gaps |
| :--- | :--- | :--- |
| **Dagster** | **Borrow ideas** (reject as engine) | Python-only; engine launches and owns runs; keys are asset × partition with static, unoverridable partition mappings; no overrides; "current" is "latest event"; storage is a Python-side SQL instance |
| **DVC** | **Borrow ideas** (reject as engine) | Rules are shell commands DVC itself runs; stages are fixed at parse time (no per-fact fan-out); `repro --dry` cannot plan transitively; hand-edits are silently overwritten; no API beyond a CLI |
| **CocoIndex** | **Borrow ideas** (reject as engine; the closest in spirit) | The engine *calls* your code (inverts ADR 0005); "preview" executes bodies; no C ABI (Rust SDK 0.1.0, crates unpublished); LMDB-only private state; no versions/current pointers/overrides |
| **Pathway** (sibling) | **Reject** | BSL 1.1 with resource caps; Differential-Dataflow Z-set model already rejected in #2 |

The strongest finding is positive for the plan: **the three engines independently converge on the
same persisted-trace idea ADR 0009 already chose**. Dagster stores `(code_version, input data
versions)` in each materialization event; DVC stores `(cmd, dep hashes, param values, out hashes)`
in `dvc.lock`; CocoIndex stores memo entries keyed by `(logic, inputs, context)` fingerprints in
LMDB. All three derive staleness by comparing that stored trace with the current world, and all
three get early cutoff from content hashes. Each also confirms a specific FactsLib design choice by
what goes wrong without it (section 5). What is missing everywhere is the combination FactsLib
specified: **host-executed jobs, recorded observations (including absence), explicit current
pointers with overrides, and a storage abstraction behind a C ABI.**

---

## Requirements Scorecard

Legend: ✅ covered as the ADR intends; 🟡 partly, or only by a workaround; ❌ not covered or
contradicted. Evidence for every cell is in the engine sections below.

| Requirement (ADR / map area) | Dagster | DVC | CocoIndex | Pathway |
| :--- | :---: | :---: | :---: | :---: |
| 0001 Rust core, C ABI, C# host | ❌ Python; Pipes subprocess | ❌ Python CLI | 🟡 Rust core, no C ABI, SDK unlaunched | ❌ Rust+Python, no C ABI |
| 0002 Rules/logic stay in host, engine domain-agnostic | 🟡 agnostic, but deps are static graph edges | ❌ rules are shell strings DVC runs | 🟡 agnostic, but engine calls the closures | 🟡 |
| 0003 Effective inputs: projection, early cutoff, rule-version bump | 🟡 cutoff via supplied data version; per-asset projection only | 🟡 output-hash cutoff; param-key projection ✅; file-level otherwise; rule version = `cmd` text | 🟡 cutoff via argument fingerprints; projection is host-passed | ❌ |
| 0003 Absence as a recorded input | ❌ | ❌ | 🟡 `None` argument re-runs the parent | ❌ |
| 0004 Full scan **and** targeted notification converge | 🟡 observable sources + runless events | 🟡 scan only (hash-state cache) | ✅ catch-up vs live, same semantics | 🟡 |
| 0005 Engine plans, host executes, optimistic commit | ❌ engine launches runs; no commit check | ❌ DVC runs the commands; dry-run cannot plan | ❌ engine runs the code; preview runs bodies | ❌ |
| 0006 Manual overrides | ❌ latest event wins | ❌ `repro` overwrites hand edits | ❌ overwrites silently | ❌ |
| 0007 Immutable versions, explicit current pointers | 🟡 immutable events, "current" = latest | 🟡 `dvc.lock` is the pointer, history is git | ❌ only the latest record is kept | ❌ |
| 0008 Pluggable storage | 🟡 pluggable, but Python ABCs | ❌ YAML + local cache | ❌ LMDB only (v0.3.x needed Postgres) | ❌ |
| 0009 Staleness derived from persisted state | ✅ | ✅ | ✅ | 🟡 snapshot-based |
| 0009 Runs recorded, unfinished runs reported | ✅ run storage + monitoring daemon | ❌ no run records | 🟡 `prev_possible_records` after interruption | 🟡 |
| 0010 Explicit `CancellationToken` | n/a | n/a | n/a | n/a |
| Keyed facts and selections (#1) | 🟡 asset × partition, static mappings | ❌ static stages | 🟡 component paths; selection is host code | ❌ |
| License | ✅ Apache-2.0 | ✅ Apache-2.0 | ✅ Apache-2.0 | ❌ BSL 1.1 + caps |

ADR 0010 governs FactsLib's own C# API and has no bearing on adopting an engine.

---

## 0. The Reference Scenario Used Throughout

From the [#3 audit](https://github.com/AntonC9018/FactsLib/blob/research/thesis-automation-fact-prototype/docs/research/thesis-automation-fact-prototype.md),
reduced to the shape that stresses an engine:

```text
scan (image|pdf) ──split──► page image ──OCR──► extraction {name, title, orientation}
                                                   │ projection: {name, title}
                                                   ▼
workbook row ──────────────────────────► assignment (page → thesis)   key: ThesisId ≠ DocumentId
                                                   ▼
thesis pdf ──OCR──► extraction ──► assignment ──► CompletePackage(thesis) ──► ZIP
                                   (selection by thesis: gathers N pages from many documents)
```

The features that matter: **(a)** per-fact keys with fan-out discovered at run time (a PDF becomes
N pages); **(b)** a consumer that selects inputs under a different key than the provider's
(`ThesisId` vs `DocumentId`); **(c)** projection (changing `orientation` must not re-run
`assignment`); **(d)** absence (a page that has not arrived yet); **(e)** slow, side-effecting jobs
(OCR, ZIP) run by the host; **(f)** a user overriding an extraction.

### Experiments run for this note

Each engine got a reduced scenario (one document → `extraction` → `assignment` → `package`),
executed locally from `pip` installs of the pinned versions. The reduced scripts are shown in
sections 1.5 and 3.5; results are quoted in the engine sections:

| What was tested | Dagster 1.13.32 | DVC 3.67.1 | CocoIndex 1.3.1 |
| :--- | :--- | :--- | :--- |
| Change an upstream field consumers do not read | consumer stays `FRESH` (user data version unchanged) | no field projection on file deps: upstream **and** downstream re-run; but an upstream re-run with byte-identical output skips downstream | upstream re-runs; downstream function not called |
| Change a field consumers read | consumer `STALE`, cause `has a new dependency data version` | downstream re-runs | downstream re-runs |
| Is staleness transitive? | no: only the first stale asset is reported; its consumer stays `FRESH` | no: `dvc status` lists only the changed stage | n/a (re-runs top-down) |
| Plan without executing | status query is read-only | `repro --dry` lists only the first stage | `preview=True` **executes function bodies** (calls observed) |
| Hand-edit a derived output | n/a (no files) | `dvc status` flags it; `repro` restores the cached output | untouched while inputs are unchanged; **overwritten** on the next upstream change |

---

## 1. Dagster Software-Defined Assets

**Primary sources:** [Asset versioning and caching](https://github.com/dagster-io/dagster/blob/1.13.32/docs/docs/guides/build/assets/asset-versioning-and-caching.md),
[`data_version.py`](https://github.com/dagster-io/dagster/blob/1.13.32/python_modules/dagster/dagster/_core/definitions/data_version.py),
[`execute_step.py`](https://github.com/dagster-io/dagster/blob/1.13.32/python_modules/dagster/dagster/_core/execution/plan/execute_step.py),
[event log schema](https://github.com/dagster-io/dagster/blob/1.13.32/python_modules/dagster/dagster/_core/storage/event_log/schema.py),
[Declarative Automation](https://github.com/dagster-io/dagster/blob/1.13.32/docs/docs/guides/automate/declarative-automation/index.md),
[Pipes details](https://github.com/dagster-io/dagster/blob/1.13.32/docs/docs/integrations/external-pipelines/dagster-pipes-details-and-customization.md).

### 1.1 How it decides what is stale

- **Two versions per materialization.** An asset has a `code_version` (a string the author bumps)
  and each materialization gets a `DataVersion`. If the asset has no `code_version`, Dagster uses
  the *run id* as the code version, so every materialization gets a fresh data version and nothing
  is ever cached ([`_get_code_version`,
  L688](https://github.com/dagster-io/dagster/blob/1.13.32/python_modules/dagster/dagster/_core/execution/plan/execute_step.py#L688); the guide says the same: "Dagster assumes a different code version on every
  run").
- **Default data version = SHA-256 of (code version, sorted input data versions)**
  ([`compute_logical_data_version`, L217](https://github.com/dagster-io/dagster/blob/1.13.32/python_modules/dagster/dagster/_core/definitions/data_version.py#L217)).
  Any input version equal to the sentinel `UNKNOWN` makes the result `UNKNOWN`.
- **The author can supply the data version** (`Output(..., data_version=...)` /
  `MaterializeResult(data_version=...)`); the step then records `is_user_provided=True`
  ([L603–L625](https://github.com/dagster-io/dagster/blob/1.13.32/python_modules/dagster/dagster/_core/execution/plan/execute_step.py#L603)).
  The guide's example: a cosmetic code change that yields the same value and the same supplied
  version does not stale consumers. **This is Dagster's early cutoff.**
- **Provenance is stored as tags on the materialization event** in the event log:
  `dagster/code_version`, `dagster/data_version`, `dagster/input_data_version/<asset key>` and
  `dagster/input_event_pointer/<asset key>` (the storage id of the input event that was read)
  ([`DataProvenance`, L92](https://github.com/dagster-io/dagster/blob/1.13.32/python_modules/dagster/dagster/_core/definitions/data_version.py#L92)).
  Tags land in the `asset_event_tags` table next to `event_logs` and `asset_keys`
  ([schema.py](https://github.com/dagster-io/dagster/blob/1.13.32/python_modules/dagster/dagster/_core/storage/event_log/schema.py#L8)).
  The provenance records the input versions fetched *before* the step started; nothing rejects the
  output if an input moves during the run — the new event simply becomes the latest and is flagged
  stale by the next query.
- **Staleness is computed on demand, never stored.** `CachingStaleStatusResolver` returns
  `FRESH | STALE | MISSING` plus a list of `StaleCause`s in the categories `CODE`, `DATA`,
  `DEPENDENCIES`
  ([L272–L330](https://github.com/dagster-io/dagster/blob/1.13.32/python_modules/dagster/dagster/_core/definitions/data_version.py#L272),
  [`_get_stale_causes_materialized`, L560](https://github.com/dagster-io/dagster/blob/1.13.32/python_modules/dagster/dagster/_core/definitions/data_version.py#L560)):
  1. current definition's `code_version` ≠ provenance's → `CODE: has a new code version`;
  2. a recorded input no longer a parent → `DEPENDENCIES: removed dependency on X`;
  3. a parent absent from the provenance → `DEPENDENCIES: has a new dependency on X`;
  4. a parent's *current* data version ≠ the recorded one → `DATA: has a new dependency data
     version` (or, with no code version, `has a new dependency materialization`).
  Root causes can be walked via `get_stale_root_causes`.
- **Not transitive** (the guide says so explicitly, and the experiment confirmed it): a stale asset
  does not make its consumers stale until it is re-materialized. This is exactly the FactsLib
  *frontier* without a *potentially affected* set.
- **Public surface:** the resolver lives in `dagster._core` (underscore-private, not exported from
  `dagster/__init__.py`); the supported way to read staleness is GraphQL (`staleStatus`,
  `staleCauses`, [asset_graph.py
  L353](https://github.com/dagster-io/dagster/blob/1.13.32/python_modules/dagster-graphql/dagster_graphql/schema/asset_graph.py#L353)). Declared in the docs: the **"Materialize unsynced"** button is the human-facing "run the
  frontier".

### 1.2 Partitions, sources, checks, automation

- **Partitions** are string keys per asset: static, time-window, **dynamic** (added at run time with
  `instance.add_dynamic_partitions`, persisted in the instance), and two-dimensional
  multi-partitions. Dependencies between partitioned assets go through a `PartitionMapping`, but the
  source says "**Overriding PartitionMapping outside of Dagster is not supported. The abstract
  methods of this class may change at any time**"
  ([partition_mapping.py L42](https://github.com/dagster-io/dagster/blob/1.13.32/python_modules/dagster/dagster/_core/definitions/partitions/mapping/partition_mapping.py#L42)).
  Built-ins: identity, time-window, static, all, last, multi.
- **Staleness silently drops large fan-in.** If a partition maps to ≥ 100 upstream partitions (or
  uses `AllPartitionMapping` over a time window), those dependencies are *not* checked for data
  version changes "for performance reasons"
  ([threshold L354](https://github.com/dagster-io/dagster/blob/1.13.32/python_modules/dagster/dagster/_core/definitions/data_version.py#L354),
  [`_get_partition_dependencies`](https://github.com/dagster-io/dagster/blob/1.13.32/python_modules/dagster/dagster/_core/definitions/data_version.py#L786)).
  Read from source, not executed. For a `CompletePackage` that gathers pages from many documents,
  this is the wrong failure mode.
- **Observable source assets** are external inputs with a function that returns a `DataVersion`
  (e.g. a file hash); they run only when something runs `observe()` or a sensor/schedule triggers
  them. `AutomationCondition.eager()` treats an observation as an update only when the data version
  changed ([docs](https://github.com/dagster-io/dagster/blob/1.13.32/docs/docs/guides/automate/declarative-automation/index.md)).
  Targeted notification: `instance.report_runless_asset_event(...)` records a materialization or
  observation without a run.
- **Asset checks** are separate, versionless evaluations attached to an asset
  ([docs](https://github.com/dagster-io/dagster/blob/1.13.32/docs/docs/guides/test/asset-checks.md));
  they do not alter staleness.
- **Declarative Automation** (`eager`, `on_cron`, `on_missing`, `code_version_changed`, …) decides
  *when to request runs*; it is evaluated by the **automation condition sensor in the daemon**
  with a persisted cursor (`AssetDaemonCursor`), so unlike the stale status it *is* stateful
  ([docs: requires enabling the default sensor](https://github.com/dagster-io/dagster/blob/1.13.32/docs/docs/guides/automate/declarative-automation/index.md);
  [cursor](https://github.com/dagster-io/dagster/blob/1.13.32/python_modules/dagster/dagster/_core/definitions/asset_daemon_cursor.py)).

### 1.3 Who executes, and what must be running

- `dg.materialize(assets, instance=..., partition_key=...)` and `dg.observe(...)` run a
  **single-threaded in-process run** in the calling process
  ([materialize.py L25](https://github.com/dagster-io/dagster/blob/1.13.32/python_modules/dagster/dagster/_core/definitions/materialize.py#L25)).
  No webserver or daemon is needed for that (used in the experiment). Schedules, sensors,
  declarative automation and the run queue **do** need the daemon
  ([docs](https://github.com/dagster-io/dagster/blob/1.13.32/docs/docs/deployment/execution/dagster-daemon.md)).
- Production execution goes through a run coordinator/launcher and an executor that Dagster owns;
  the host does not get to say "I will run this job and report the result", except through
  **Pipes**: Dagster launches an external process, passes a context payload, and reads JSON messages
  back (`report_asset_materialization(data_version=...)`, check results, logs). The external process
  must be *launched by* Dagster; Java is a community implementation and TypeScript is an npm package
  per the docs.
- Instance storage defaults to SQLite files under `DAGSTER_HOME` (`history/runs.db`, per-run event
  logs); Postgres and MySQL are alternatives
  ([instance config](https://github.com/dagster-io/dagster/blob/1.13.32/docs/docs/deployment/oss/oss-instance-configuration.md)).
  Anonymous telemetry is on by default (a notice was printed on first use of a local instance;
  opt-out in `dagster.yaml`).

### 1.4 Mapping to ADRs and map areas

| ADR / area | Fit | Evidence |
| :--- | :---: | :--- |
| 0001 C ABI / C# host | ❌ | Python framework; the only non-Python integration is Pipes (child process + JSON) or GraphQL. No embeddable core. |
| 0002 Rules in host | 🟡 | Asset bodies are arbitrary code, but *what a job read* is not reported: provenance is the **declared** parents' versions at step start. A selection driven by data cannot be an observation. |
| 0003 Effective inputs | 🟡 | Early cutoff ✅ via a supplied data version (verified). Rule-version bump ✅ (`CODE` cause). Projection only by splitting into separate assets (per-asset, not per-consumer). Absence ❌: a missing upstream partition is `required_but_nonexistent`, not a recorded observation. |
| 0004 Scan + notify | 🟡 | Observable sources are the scan; runless events are the notification; both land in the same event log. No cheap identity-plus-hash diff built in. |
| 0005 Plan vs execute | ❌ | Status is a read-only query, but the engine selects and launches runs; Pipes inverts control. No "commit result with expected input versions" check. |
| 0006 Overrides | ❌ | A runless materialization can stand in for an override, but the next computed run silently supersedes it; no drift record, no policy. |
| 0007 Immutable versions + pointers | 🟡 | Events are append-only and immutable, but "current" is "latest materialization/observation by event id" ([`_get_latest_data_version_record`](https://github.com/dagster-io/dagster/blob/1.13.32/python_modules/dagster/dagster/_core/definitions/data_version.py#L769)). A failed or demoted version cannot be left non-current; `wipe_assets` is the only retraction and deletes history. |
| 0008 Pluggable storage | 🟡 | Storage classes are swappable, but as Python ABCs behind SQLAlchemy; a C#-owned store would need a Python adapter. |
| 0009 Derived from persisted state | ✅ | The best match of the three: stale status is a pure function of the event log plus current definitions. Runs are recorded; the optional run-monitoring daemon handles run workers that died. |
| Keys and selections | 🟡 | `AssetKey × partition key`, string-valued. Provider and consumer keys can differ only through a built-in mapping; data-dependent mappings (page → thesis from OCR output) are unsupported. |
| License | ✅ | Apache-2.0. |

### 1.5 The scenario in Dagster

Run for real (reduced to `extraction → assignment → package`, one dynamic partition `doc1`):

```python
import dagster as dg

docs = dg.DynamicPartitionsDefinition(name="docs")

@dg.asset(partitions_def=docs, code_version="v1")
def extraction(context):
    # data version = hash of the projection consumers read: (name, title), NOT orientation
    return dg.MaterializeResult(data_version=dg.DataVersion(h(scan["name"], scan["title"])))

@dg.asset(partitions_def=docs, deps=[extraction], code_version="v1")
def assignment(context):
    return dg.MaterializeResult(data_version=dg.DataVersion(h("assigned", scan["name"])))

@dg.asset(partitions_def=docs, deps=[assignment], code_version="v1")
def package(context):
    return dg.MaterializeResult()

inst = dg.DagsterInstance.local_temp(tempdir=work)
inst.add_dynamic_partitions("docs", ["doc1"])
dg.materialize([extraction, assignment, package], partition_key="doc1", instance=inst)
# change orientation, re-run only `extraction`           -> assignment FRESH   (cutoff)
# change title,       re-run only `extraction`           -> assignment STALE:
#                                   "has a new dependency data version"; package still FRESH
```

The full scenario needs three things the engine does not offer cleanly:

```python
pages  = dg.DynamicPartitionsDefinition(name="pages")     # a sensor must add "doc1/p3" after the split
theses = dg.DynamicPartitionsDefinition(name="theses")    # keys unrelated to page keys

@dg.asset(partitions_def=theses,
          deps=[dg.AssetDep(assignment, partition_mapping=dg.AllPartitionMapping())])
def complete_package(context): ...
# 1. Page keys exist only after `split` ran: a sensor (daemon) must add the partitions.
# 2. page -> thesis depends on OCR output; PartitionMapping subclasses are unsupported, so the
#    package depends on ALL pages: any page change stales every package, and with >= 100 pages
#    the dependency is not checked at all (data_version.py L354).
# 3. The user override of an extraction is a runless materialization; the next OCR run replaces it.
```

### 1.6 Verdict: borrow ideas; reject as the engine

Blocking gaps: (1) no C ABI or embeddable core; Pipes makes the host a child process Dagster
controls (ADR 0001/0005); (2) data-dependent selection and absence cannot be modelled (ADR
0002/0003, map area "Keys and selections"); (3) "current = latest event" with no overrides (ADR
0006/0007); (4) storage not behind a host-implementable abstraction (ADR 0008).

---

## 2. DVC Pipelines

**Primary sources:** [`dvc.yaml` reference](https://github.com/iterative/dvc.org/blob/e1ba40dabde0ca6e9a8b192b304ff97a586ae4bf/content/docs/user-guide/project-structure/dvcyaml-files.md),
[`dvc repro`](https://github.com/iterative/dvc.org/blob/e1ba40dabde0ca6e9a8b192b304ff97a586ae4bf/content/docs/command-reference/repro.md),
[`dvc status`](https://github.com/iterative/dvc.org/blob/e1ba40dabde0ca6e9a8b192b304ff97a586ae4bf/content/docs/command-reference/status.md),
[`dvc commit`](https://github.com/iterative/dvc.org/blob/e1ba40dabde0ca6e9a8b192b304ff97a586ae4bf/content/docs/command-reference/commit.md),
and source [`stage/__init__.py`](https://github.com/iterative/dvc/blob/3.67.1/dvc/stage/__init__.py),
[`repo/reproduce.py`](https://github.com/iterative/dvc/blob/3.67.1/dvc/repo/reproduce.py),
[`stage/serialize.py`](https://github.com/iterative/dvc/blob/3.67.1/dvc/stage/serialize.py),
[`stage/cache.py`](https://github.com/iterative/dvc/blob/3.67.1/dvc/stage/cache.py),
[`dependency/param.py`](https://github.com/iterative/dvc/blob/3.67.1/dvc/dependency/param.py).

### 2.1 How it decides what is stale

- **`dvc.yaml`** declares stages: `cmd`, `deps` (paths), `params` (keys in `params.yaml` or other
  files), `outs`/`metrics`/`plots`, `frozen`, `always_changed`, `wdir`, plus `foreach`/`matrix`
  templating. The graph is the dependency/output path wiring between stages.
- **`dvc.lock`** is the persisted trace, one entry per stage
  ([`to_single_stage_lockfile`](https://github.com/iterative/dvc/blob/3.67.1/dvc/stage/serialize.py#L143)):
  the `cmd`, each dep as `path + md5 + size`, each param as the **key and its value**, and each out
  as `path + md5 + size`. Observed lockfile after a run:

  ```yaml
  # condensed from the experiment's dvc.lock (hashes shortened)
  stages:
    extract:
      cmd: python extract.py
      deps:
      - {path: extract.py,      hash: md5, md5: eaff72…, size: 187}
      - {path: scans/s1.txt,    hash: md5, md5: 64e487…, size: 25}
      outs:
      - {path: extraction.json, hash: md5, md5: a77861…, size: 66}
  ```
- **A stage is changed** iff `changed_stage() or changed_deps() or changed_outs()`
  ([`Stage.changed`, L361](https://github.com/iterative/dvc/blob/3.67.1/dvc/stage/__init__.py#L361)):
  1. `changed_stage`: for `dvc.yaml` stages this is just `cmd_changed` — the `cmd` text differs from
     the one in `dvc.lock` (reported as `changed command`,
     [L810](https://github.com/iterative/dvc/blob/3.67.1/dvc/stage/__init__.py#L808)). There is no
     rule version: editing a script is noticed only because the script is listed as a dep. (The
     md5 over the normalised definition,
     [`compute_md5`](https://github.com/iterative/dvc/blob/3.67.1/dvc/stage/utils.py#L144), is the
     legacy single-stage `.dvc` file mechanism.)
  2. `changed_deps`: a dep's current hash ≠ the one in the lock, or a param value ≠ locked value;
  3. `changed_outs`: an output on disk ≠ its locked hash (or missing from the cache).
  `always_changed` and stages with no deps/outs always count as changed; `frozen` never does.
- **Comparison is against the stage's own lock entry, not upstream's.** `repro` walks the stages in
  post-order and evaluates each only after the previous ones ran
  ([`_reproduce`, L158](https://github.com/iterative/dvc/blob/3.67.1/dvc/repo/reproduce.py#L158)).
  So early cutoff is automatic and content-based: if an upstream stage re-runs and writes
  byte-identical output, downstream deps hash the same and the stage is skipped (observed).
- **Params are a real projection.** `ParamsDependency` records only the declared keys and compares
  per key (`modified`/`new`/`deleted`)
  ([`workspace_status`](https://github.com/iterative/dvc/blob/3.67.1/dvc/dependency/param.py#L124)).
  Whole files and directories are hashed whole (a directory dep or out is one tree hash).
- **Run cache.** Before running, DVC looks up `hash(cmd, dep hashes, param values)` in
  `.dvc/cache/runs/…` and, on a hit, restores the cached outputs instead of running
  ([`StageCache`](https://github.com/iterative/dvc/blob/3.67.1/dvc/stage/cache.py#L66),
  [`run_stage`](https://github.com/iterative/dvc/blob/3.67.1/dvc/stage/run.py#L166)). Observed:
  `Stage 'extract' is cached - skipping run, checking out outputs`.
- **Non-file dependencies:** `params`, `dvc import-db` (a database query as a dependency; DVC
  "always force[s] update" it "since we don't know if it's changed",
  [`Stage.update`](https://github.com/iterative/dvc/blob/3.67.1/dvc/stage/__init__.py#L465)),
  and repo/`dataset` imports. Anything else must be rendered into a file first.
- **Where state lives:** `dvc.lock` (YAML, committed to git — git is the history), `.dvc/cache`
  (content-addressed objects + run cache), and a local SQLite hash-state cache keyed by
  mtime/inode so rescans are cheap (`dvc_data.hashfile.state.State`, referenced in
  [`repo/__init__.py`](https://github.com/iterative/dvc/blob/3.67.1/dvc/repo/__init__.py#L162)).

### 2.2 Plan vs execute

- `dvc status` evaluates every stage independently against the *current* workspace. Observed, with
  `extract → assign` and a changed scan: only `extract: changed deps: modified: scans/s1.txt` is
  listed; `assign` is not, because `extraction.json` has not changed *yet*. **Status is the
  frontier, with no potentially-affected set.**
- `dvc repro --dry` skips execution, so downstream stages are judged against stale files. Observed:
  `Repo.reproduce(dry=True)` returned `['extract']` and printed `Stage 'assign' didn't change,
  skipping`. A full-graph plan therefore cannot be obtained without running the jobs.
- `plan_repro` only returns the static topological order
  ([L65](https://github.com/iterative/dvc/blob/3.67.1/dvc/repo/reproduce.py#L65)).
- DVC runs the `cmd` itself (`dvc/stage/run.py` spawns a shell). There is no "host executes and
  commits the result" mode, though `--no-exec`/`--no-commit` plus `dvc commit` approximates it for
  files.

### 2.3 API surface

- `dvc.api` (`open`, `read`, `get_url`, `params_show`, `metrics_show`, `exp_show`, `exp_save`,
  `artifacts_show`, `DVCFileSystem`) is documented as programmatic access to *stored data*, not
  pipeline control ([API index](https://github.com/iterative/dvc.org/blob/e1ba40dabde0ca6e9a8b192b304ff97a586ae4bf/content/docs/api-reference/index.md)).
- `dvc.repo.Repo` (`status()`, `reproduce(dry=...)`, `index.stages`) works from Python (used in
  the experiment) but is not part of the documented API; I found no stability promise (unverified
  beyond that absence). A non-Python host would shell out to `dvc status --json` / `dvc repro`.

### 2.4 Mapping to ADRs and map areas

| ADR / area | Fit | Evidence |
| :--- | :---: | :--- |
| 0001 C ABI / C# host | ❌ | Python CLI + internal Python classes. |
| 0002 Rules in host | ❌ | A rule is a shell command DVC executes; inputs are paths declared up front. |
| 0003 Effective inputs | 🟡 | Output-hash early cutoff ✅ (observed). Param-key projection ✅. File/dir granularity otherwise (observed: an `orientation` change inside `extraction.json` re-ran `assign`). Rule version = the `cmd` text only. Absence: a missing dep is `deleted`; a glob/selection cannot be observed. |
| 0004 Scan + notify | 🟡 | Always a scan (cheap thanks to the mtime/inode state cache). No "this path changed" notification. |
| 0005 Plan vs execute | ❌ | DVC runs jobs; `--dry` cannot see past the frontier (observed). |
| 0006 Overrides | ❌ | Observed: after hand-editing `extraction.json`, `dvc status` reported `changed outs` on `extract` and `changed deps` on `assign`; `dvc repro` then printed `Stage 'extract' is cached - skipping run, checking out outputs` and **restored the original file**. `dvc commit` forces DVC to accept the edited content into `dvc.lock`, which is an override of sorts but records no drift and no reason. |
| 0007 Immutable versions + pointers | 🟡 | Cache objects are immutable and content-addressed; `dvc.lock` *is* the explicit current pointer per stage; history is git history. This is the nearest shape to ADR 0007, but one pointer per stage, not per fact. |
| 0008 Pluggable storage | ❌ | Object storage remotes are pluggable; state is YAML + local files. |
| 0009 Derived from persisted state | ✅ | `lock` + workspace → status; no dirty set. No run records. |
| Keys and selections | ❌ | Stages are fixed at parse time. `foreach`/`matrix` expand from a list in `dvc.yaml` or `params.yaml` ([docs](https://github.com/iterative/dvc.org/blob/e1ba40dabde0ca6e9a8b192b304ff97a586ae4bf/content/docs/user-guide/project-structure/dvcyaml-files.md)), not from discovered data; per-page stages cannot appear because a PDF was split. |
| License | ✅ | Apache-2.0. |

### 2.5 The scenario in DVC

```yaml
# params.yaml:  documents: [d1, d2, d3]      theses: [t1, t2]   <- must be known ahead of time
stages:
  split:
    foreach: ${documents}
    do:
      cmd: python split.py scans/${item}.pdf pages/${item}/
      deps: [split.py, "scans/${item}.pdf"]
      outs: ["pages/${item}/"]            # a directory: N pages, ONE hash, no per-page staleness
  extract:
    cmd: python ocr.py pages/ extractions/   # one stage for every page (directory granularity)
    deps: [ocr.py, pages/]
    outs: [extractions/]                    # any page change re-hashes the whole directory
  assign:
    cmd: python assign.py extractions/ workbook.xlsx assignments/
    deps: [assign.py, extractions/, workbook.xlsx]
    params: [assignment.threshold]          # key-level projection works here
    outs: [assignments/]
  package:
    foreach: ${theses}
    do:
      cmd: python package.py ${item} assignments/ out/${item}.zip
      deps: [package.py, assignments/]      # depends on the whole directory, not on its pages
      outs: ["out/${item}.zip"]
```

Everything is coarse: the only way to get per-page cutoff is to turn each page into a stage listed
in `params.yaml`, which is the "fan-out known up front" constraint again. Overrides are ADR-0006
violations by construction (a user-edited `extractions/p3.json` is reverted by the next `repro`).

### 2.6 Verdict: borrow ideas; reject as the engine

Blocking gaps: (1) DVC executes shell commands and cannot plan transitively (ADR 0005); (2) no
dynamic keys (map area "Keys and selections"); (3) no overrides, drift or run records (ADR 0006,
0009 run bookkeeping); (4) CLI-only embedding (ADR 0001); (5) no storage abstraction (ADR 0008).
For a *file-only, statically known* pipeline DVC is excellent and needs nothing else.

---

## 3. CocoIndex

**Primary sources:** [`AGENTS.md`](https://github.com/cocoindex-io/cocoindex/blob/v1.3.1/AGENTS.md),
docs in [`docs/src/content/docs`](https://github.com/cocoindex-io/cocoindex/tree/v1.3.1/docs/src/content/docs)
([function](https://github.com/cocoindex-io/cocoindex/blob/v1.3.1/docs/src/content/docs/programming_guide/function.mdx),
[memoization keys](https://github.com/cocoindex-io/cocoindex/blob/v1.3.1/docs/src/content/docs/advanced_topics/memoization_keys.mdx),
[internal storage](https://github.com/cocoindex-io/cocoindex/blob/v1.3.1/docs/src/content/docs/advanced_topics/internal_storage.mdx),
[live mode](https://github.com/cocoindex-io/cocoindex/blob/v1.3.1/docs/src/content/docs/programming_guide/live_mode.mdx),
[custom target connector](https://github.com/cocoindex-io/cocoindex/blob/v1.3.1/docs/src/content/docs/advanced_topics/custom_target_connector.mdx)),
[`rust/core`](https://github.com/cocoindex-io/cocoindex/tree/v1.3.1/rust/core/src),
[`state_store/storage.rs`](https://github.com/cocoindex-io/cocoindex/blob/v1.3.1/rust/core/src/state_store/storage.rs).

**Version caveat.** The v1 line (v1.0.0 on 2026-04-22, v1.3.1 on 2026-11-27) is a rewrite of the
v0.3.x line, which asked for a Postgres database for its internal state
([v0.3.39 install docs](https://github.com/cocoindex-io/cocoindex/blob/v0.3.39/docs/src/content/docs/getting_started/installation.mdx)).
Everything below is v1.3.1. Older descriptions ("tracking tables in Postgres") do not apply.

### 3.1 Architecture

- **Rust core + two SDKs.** `rust/core` (`cocoindex_core`: engine, state, state_store, inspect),
  `rust/py` (PyO3 bindings, a `cdylib`), and `rust/sdk/cocoindex` (a Rust SDK, version `0.1.0`).
  [`AGENTS.md`](https://github.com/cocoindex-io/cocoindex/blob/v1.3.1/AGENTS.md) says "The Rust SDK
  isn't launched yet". Neither `cocoindex` nor `cocoindex_core` exists on crates.io (API checked
  2026-12-06; workspace version is a `999.0.0` placeholder). No `extern "C"` / `no_mangle` anywhere
  in `rust/`. Python is the primary SDK.
- **Declarative model.** "`TargetState = Transform(SourceState)`": the app's main function runs from
  the root and *declares* target states (files, rows, vectors); the engine diffs them against the
  previous run and applies creates/updates/deletes
  ([core concepts](https://github.com/cocoindex-io/cocoindex/blob/v1.3.1/docs/src/content/docs/programming_guide/core_concepts.mdx)).
- **Processing components** are mounted at **stable component paths**
  (`coco.component_subpath("process", file_key)`; a `StableKey` is `None | bool | int | str | bytes
  | UUID | Symbol | tuple`). A path identifies a unit of work across runs and **owns** its target
  states: if a path stops being mounted, its target states are cleaned up.

### 3.2 Persisted state and change detection

- **State is an LMDB database** (`heed`), one environment per `db_path`, holding "target states and
  memoization results" ([internal storage](https://github.com/cocoindex-io/cocoindex/blob/v1.3.1/docs/src/content/docs/advanced_topics/internal_storage.mdx);
  [`storage.rs`](https://github.com/cocoindex-io/cocoindex/blob/v1.3.1/rust/core/src/state_store/storage.rs)).
  The map starts at 4 GiB and doubles on demand; one environment per path per process. The format
  is shared between the Python and Rust SDKs, readable without loading the app
  (`cocoindex ls/show --db`, `cocoindex.inspect`), but not a documented interchange format.
- **Memoization** (`@coco.fn(memo=True)`) keys a function call on three fingerprints: **logic**
  (its source, `deps`, or an explicit `version`), **inputs** (its arguments), and **context** values
  marked `detect_change`. Logic fingerprints propagate up the call chain by *runtime invocation*;
  input fingerprints do not
  ([function docs](https://github.com/cocoindex-io/cocoindex/blob/v1.3.1/docs/src/content/docs/programming_guide/function.mdx)).
  On a hit the body is skipped and the previously declared target states and return value are
  replayed.
- **The engine does not observe what a function read; it fingerprints what it was given.**
  Projection and early cutoff therefore depend on the host passing only the projected arguments
  (or transforming one with `memo_key=` / `__coco_memo_key__`). Observed: with
  `assign(name, title)` called from `process_doc`, changing only `orientation` re-ran `extract` but
  not `assign` (cutoff, because the *call's arguments* were equal).
- **Data dependencies** (`ctx.use_data_dep` / `coco.use_data_dep`) are the closest thing to
  FactsLib's **observation**: a function records `(kind, key, state)` for something it read outside
  its arguments (a file's mtime+digest, an ETag), and on the next run a registered **validator**
  compares the stored state with the world cheaply (mtime first, then a content hash) before the
  entry is reused. A parent is skipped only if its own entry and every descendant that recorded a
  data dependency validate
  ([memo state
  validation](https://github.com/cocoindex-io/cocoindex/blob/v1.3.1/docs/src/content/docs/programming_guide/function.mdx)).
- **Custom targets** implement `TargetHandler.reconcile(key, desired, prev_possible_records,
  prev_may_be_missing)` returning an action plus a **tracking record** that is persisted;
  `reconcile` must be side-effect free and a sink applies actions later
  ([custom target connector](https://github.com/cocoindex-io/cocoindex/blob/v1.3.1/docs/src/content/docs/advanced_topics/custom_target_connector.mdx)).
  `prev_possible_records` holds several records "due to interrupted updates" — a crash-safety
  device.
- **Sources and liveness.** Catch-up mode scans every source and processes only what changed; live
  mode (`LiveMapView` = scan then watch, `LiveMapFeed` = stream only, e.g. Kafka) keeps running and
  applies deltas. `component_selector=` updates only some component paths
  ([live mode](https://github.com/cocoindex-io/cocoindex/blob/v1.3.1/docs/src/content/docs/programming_guide/live_mode.mdx),
  [app](https://github.com/cocoindex-io/cocoindex/blob/v1.3.1/docs/src/content/docs/programming_guide/app.mdx)).
  This is the same *full scan vs targeted notification* pair as ADR 0004, with the same results by
  construction.

### 3.3 Plan vs execute, embedding

- **The engine runs your code.** `app.update()` executes the main function on CocoIndex's runtime;
  functions are Python callables (or Rust closures); GPU pools, batching, rate limits, timeouts and
  retries are engine features. "Preview" (`update(preview=True)`, `cocoindex update --preview`)
  "computes the target actions without applying them", but computing them *requires running the
  bodies*: observed `calls={'extract': 1, 'assign': 1}` during a preview that changed one document.
  It plans **target writes**, not a queue of jobs for a host to run.
- **Embedding outside Python:** only through the unlaunched Rust SDK, or by writing a C ABI around
  unpublished crates whose async, callback-driven API is the opposite of ADR 0001's data-in/data-out
  surface and ADR 0005's "engine never calls slow host code".
- **Host-driven `update` is supported** (an `App` is started and awaited in your process; no server
  or daemon is required), so the host *does* choose when to run — but not how the jobs are
  scheduled.

### 3.4 Mapping to ADRs and map areas

| ADR / area | Fit | Evidence |
| :--- | :---: | :--- |
| 0001 C ABI / C# host | 🟡 | Rust core is attractive, but there is no C ABI, the crates are unpublished, and the Rust SDK is "not launched". |
| 0002 Rules in host | 🟡 | The engine is domain-agnostic; but rules are closures the **engine calls**, and what a job "observed" is only its arguments (+ optional data deps). |
| 0003 Effective inputs | 🟡 | Argument-fingerprint cutoff ✅ (observed). Rule versioning ✅ (auto source fingerprint, or `version=`). Data deps with validators ✅ (closest to *observation*). Absence: passing `None` as an argument re-runs on arrival (works, but only because the parent re-runs). |
| 0004 Scan + notify | ✅ | Catch-up vs live; same semantics. |
| 0005 Plan vs execute | ❌ | The engine calls host code; preview executes bodies; no job queue, no commit-with-expected-inputs. |
| 0006 Overrides | ❌ | Observed: a hand edit survived while the component's inputs were unchanged, then was **overwritten without notice** when the title changed. No override or drift concept. |
| 0007 Immutable versions + pointers | ❌ | One memo entry/tracking record per path; no history, no non-current versions. |
| 0008 Pluggable storage | ❌ | LMDB only for internal state (targets are pluggable; the ledger is not). |
| 0009 Derived from persisted state | ✅ | Memo entries + tracking records decide what runs; no dirty set. Interrupted updates are tolerated via `prev_possible_records`. Run start/end/status records: ❌ (stats only). |
| Keys and selections | 🟡 | Stable paths are natural keys. A consumer under a different key is host code gathering inputs in a parent component; the parent re-runs each update (cheap when its children validate) and passes the selection as an argument. |
| License | ✅ | Apache-2.0. Young (v1.0.0 in 2026-04) and fast-moving (30+ releases in the seven months since v1.0.0). |

### 3.5 The scenario in CocoIndex

Run for real in reduced form (documents → `extract` → `assign` → files); the full sketch below was
not run. Key idea: a component per document, then a component per thesis whose **arguments are the
selected pages**.

```python
@coco.fn(memo=True)
def extract(raw: bytes) -> dict:                      # OCR; cutoff if the bytes are the same
    return ocr(raw)

@coco.fn(memo=True)
def assign(name: str, title: str) -> str:             # only the projection is an argument
    return thesis_id_for(name, title)

@coco.fn(memo=True)
async def scan_component(doc: Doc) -> Assigned:       # one component per scanned document
    ex = extract(doc.bytes)
    return Assigned(doc.key, assign(ex["name"], ex["title"]), ex["page_type"], fingerprint(ex))

@coco.fn(memo=True)
def package(thesis: str, pages: list[PageRef], target: DirTarget) -> None:
    target.declare_file(filename=f"{thesis}.zip", content=build_zip(pages))   # host-side effect

@coco.fn
async def app_main(docs: Mapping[str, Doc], out: Path) -> None:
    target = await coco.use_mount(localfs.declare_dir_target, out)
    assigned = [await coco.use_mount(coco.component_subpath("scan", k), scan_component, d)
                for k, d in docs.items()]
    by_thesis = group_pages(assigned)                 # selection by ThesisId happens HERE, in host code
    await coco.mount_each(package, {t: (t, sorted(p)) for t, p in by_thesis.items()}.items(), target)
```

What works: per-key components, cutoff by argument equality, absence (a thesis missing a page has a
shorter `pages` argument; the page arriving changes it), target cleanup. What does not: `package`
runs *inside* the engine (the ZIP building is a function the engine calls, with retries and batching
it owns), the host cannot defer or queue it, the "plan" runs OCR, and there is no place to record a
user override or a non-current version.

### 3.6 Verdict: borrow ideas; reject as the engine

Blocking gaps: (1) the engine calls host code (ADR 0005); (2) no C ABI and an unpublished,
callback-shaped Rust surface (ADR 0001); (3) no override, version, or current-pointer model (ADRs
0006, 0007); (4) LMDB-only private state (ADR 0008). It is the best *reference design* of the three
for ADRs 0003, 0004 and 0009, and worth re-checking if it ever ships a stable host-driven core.

---

## 4. Pathway (brief)

- **What it is:** a Rust engine (`crate-type = ["cdylib", "lib"]`) built on a vendored
  `timely` / `differential-dataflow` ([Cargo.toml](https://github.com/pathwaycom/pathway/blob/v0.32.1/Cargo.toml)),
  driven from Python; incremental *streaming* tables with joins/windows. This is the Z-set family
  already rejected for opaque host jobs in [#2](https://github.com/AntonC9018/FactsLib/issues/2).
- **Persistence** is snapshot/operator-state for restart; the licensing guide lists "Full
  persistence" under the paid **Scale** tier.
- **License:** **BSL 1.1**, converting to Apache-2.0 four years after each version's merge; the
  additional-use grant limits production use to one machine, caps resources (guide: 8 GB RAM and
  4 cores for Community), forbids "Stream Data Processing Service"s and modified derivatives
  ([LICENSE.txt](https://github.com/pathwaycom/pathway/blob/v0.32.1/LICENSE.txt),
  [licensing guide](https://github.com/pathwaycom/pathway/blob/v0.32.1/docs/2.developers/4.user-guide/10.introduction/65.licensing-guide.md)).
- **Verdict: reject** (license + model). Not examined beyond this.

---

## 5. What Each Engine Confirms About FactsLib's ADRs

| ADR | Confirmed by | How |
| :--- | :--- | :--- |
| 0003 three-valued staleness | Dagster | Non-transitive stale status needs a separate potentially-affected closure to drive a queue; Dagster computes none, DVC `--dry` demonstrates the failure |
| 0003 absence is an input | Dagster, DVC | A missing parent partition / `deleted` path is treated as an error or a cause string, never as an observation that a later arrival invalidates |
| 0003 rule version bump | All | `code_version`, `cmd` text, logic fingerprints — all three invalidate on rule change; Dagster's missing-version default (run id ⇒ never cache) is a good safe default |
| 0005 plan ≠ execute | DVC, CocoIndex | `--dry` and `preview` both show that a planner which also *executes* cannot see past the frontier or must run slow work to plan |
| 0006 overrides need a policy | DVC, CocoIndex | Both overwrite silently (observed). Dagster supersedes silently |
| 0007 explicit pointers | Dagster, DVC | "Latest by id/time" fails demotion and retraction; `dvc.lock` as an explicit pointer is the nearest working example |
| 0009 derive from persisted state | All | All three do it successfully, and none keeps a dirty set as the source of truth |

---

## 6. Overall Recommendation

**Keep building FactsLib's core as planned. Do not adopt or embed Dagster, DVC, CocoIndex or
Pathway.** The decisive reasons are structural and cannot be patched around:

1. **They own execution.** Dagster launches runs, DVC runs shell commands, CocoIndex calls your
   closures. ADR 0005 (engine plans, host executes, optimistic commit) is the opposite contract,
   and it is what lets a C# host run OCR and ZIP building in its own concurrency model.
2. **Keys are static in each.** Asset×partition with unoverridable mappings, hard-coded stage
   lists, or component paths whose selection logic is re-run in a parent. FactsLib's *observations
   with absence* and *host-defined selection* have no counterpart.
3. **No current-pointer / override model.** Everyone treats "the latest result" as truth and
   overwrites hand edits (Dagster supersedes, DVC and CocoIndex revert/overwrite, observed).
4. **No embeddable, storage-abstracted core.** Python frameworks (Dagster, DVC) or an unlaunched
   Rust SDK (CocoIndex) with a private LMDB ledger; none has a C ABI.

**When to look again:** if CocoIndex publishes a stable, host-driven core (a "plan the target
actions without running user code; host executes; host commits" API) or a C ABI; or if the dogfood
host turns out to be Python-only and file-shaped, in which case DVC (static pipelines) or CocoIndex
(per-item pipelines) would be cheaper than FactsLib for that one host.

**Where these engines *are* useful to FactsLib:** as *oracles* for differential tests of simple
cases (file-only subgraphs: DVC's `status`/`repro` outcomes; per-key subgraphs: CocoIndex's call
counts), and as sources of the ideas below. This is speculative and needs a later ticket.

---

## 7. Concrete Ideas to Borrow

**Persisted-trace shape**
1. **Dagster's provenance record** is exactly an ADR 0009 trace: `(code_version, input data
   versions, input event ids, is_user_provided)` per materialization. Store, per job result:
   `rule_version`, per-observation `(site, observed_version_id, observed_hash)`, and a
   `hash_is_host_supplied` flag. Keep the **input version id**, not only the hash (Dagster's
   `input_event_pointer`): it makes optimistic commit (ADR 0005) a pointer comparison.
2. **Default effective hash = H(rule_version, sorted observation hashes); allow the rule to supply
   its own output hash** (Dagster `data_version`, DVC output hash). This is early cutoff when a
   rule's result is semantically unchanged. A rule without a version should be **always stale**,
   not "cached forever" (Dagster's run-id default).
3. **An `UNKNOWN` sentinel that poisons downstream** (Dagster `UNKNOWN_DATA_VERSION`): an input
   whose hash could not be computed must never compare equal to anything.

**Staleness reporting**
4. **Cause taxonomy** `CODE | DATA | DEPENDENCIES` with reasons (`has a new code version`,
   `removed dependency on X`, `has a new dependency on X`, `has a new dependency data version`) and
   a **root-cause walk** (`get_stale_root_causes`). Adopt as the *reason* field of a frontier entry
   and as drift-record kinds; "dependency set changed" is a real third trigger beside rule version
   and observed hash and must be diffed when the observation list differs.
5. **Report the frontier and the potentially affected set separately**, because both Dagster's
   stale status and DVC's `status`/`--dry` stop at the frontier (observed). A queue needs the
   closure.
6. **Never silently drop a dependency for performance.** Dagster skips deps with ≥ 100 partitions;
   FactsLib should instead observe a *set* (one hash over an ordered member list) for large
   selections like "all pages of a thesis".

**Dependencies and projections**
7. **Key-level projection with recorded values** (DVC params): store the projected field values in
   the observation, not only a hash, so a stale report can say *which field* changed
   (`modified: title`). Cheap for small projections, useful for drift records.
8. **Directory/collection dependencies are one hash** in DVC and destroy per-key staleness (scenario
   sketch 2.5). Confirms keeping per-key facts and a set-observation for gathers.
9. **Cheap-then-exact validation** (CocoIndex memo states: mtime first, then content hash; DVC's
   mtime/inode state cache): the form for ADR 0004's "identity-plus-content-hash" rescan of external
   inputs; store `(stat_signature, content_hash)` per input fact.
10. **`use_data_dep(kind, key, state)` + validator** is a precedent for the *observation* of
    anything outside the fact graph (a setting, a file path) with a registered revalidator; maps
    to #1's "observing absence" and the optional directory scanner companion.

**Execution and recovery**
11. **Interrupted-update tolerance** (CocoIndex `prev_possible_records`, `prev_may_be_missing`):
    when a host effect may or may not have happened, keep *all possible* prior effect records and
    reconcile idempotently. Fits ADR 0009's "host-side effects must be idempotent" and the run
    recovery on startup.
12. **Frontier-first user actions** ("Materialize unsynced", `component_selector=`): an API that
    runs a *selected slice* of the frontier (by scope or kind) is a natural scheduler primitive.
13. **Flags on rules**: DVC `always_changed` and `frozen` ≈ a rule that is always stale and a rule
    whose outputs are pinned. Useful for #1's "override lifecycle" (a frozen job is an override
    that cannot be re-derived).

**Overrides**
14. **`dvc commit` as "adopt external state"**: accept the current workspace content as the
    result's new version without running the job; the missing piece (which FactsLib must add) is
    recording it as an *override version* with the input observations it was made against, so a
    later input change produces a drift record instead of a silent overwrite.
15. **Asset checks**: validations that attach to a specific fact version without altering its
    staleness; a candidate shape for post-hoc validation results and drift reports.

**Operations**
16. **Inspect without loading the app** (`cocoindex ls/show --db`, `cocoindex.inspect`): provide a
    `facts inspect` over the SQLite file; and keep the schema documented, not private.
17. **Stable key union** (`StableKey = None | bool | int | str | bytes | UUID | tuple`) as a model
    for ADR 0001's stable byte-encoded keys.
18. **Pipes-style out-of-process hosts** (bootstrap payload → context payload → JSON messages) is a
    ready pattern if a later non-C-ABI host (a script runner) is wanted.

---

## 8. Not Verified / Caveats

- Everything about commercial Dagster+ and the DVC Studio products is out of scope and unverified.
- Dagster: the ≥100-partition skip is read from source (`data_version.py` L354, L786) and not
  executed. "Default storage SQLite" is from the instance docs; the telemetry notice was observed,
  its traffic was not traced.
- DVC: `dvc.repo.Repo` was used from Python in the experiment, but its stability is unverified
  (no documentation found). The "SQLite hash-state cache" is inferred from `State(...)` in
  `repo/__init__.py`; its on-disk schema was not examined.
- CocoIndex: the crates.io absence was checked once via the registry API on 2026-12-06. The Rust
  SDK's "not launched" status is `AGENTS.md`'s wording at v1.3.1 and may change. v0.3.x Postgres
  use is taken from the v0.3.39 installation page.
- Pathway: only licence, build and persistence docs were read; the engine itself was not run.
- The full-scenario sketches (1.5 second block, 2.5, 3.5) are unrun illustrations. The reduced
  scenarios behind the observed outcomes were run on Dagster 1.13.32, DVC 3.67.1 and CocoIndex 1.3.1
  (Python 3.13/3.14, Linux).
