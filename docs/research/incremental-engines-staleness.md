# How Existing Incremental Engines Decide What Is Stale

Research note for [Issue #2: How do existing incremental engines decide what is stale?](https://github.com/AntonC9018/FactsLib/issues/2) on the [Wayfinder map](https://github.com/AntonC9018/FactsLib/issues/1).

This note surveys seven established families of incremental-computation and build engines against primary sources, gives a Rust-ish pseudocode sketch of each core algorithm, and closes with the simplest hand-rolled design that fits FactsLib's constraints: **persisted state as the sole source of truth** (ADR 0009), **host-driven execution** (ADR 0005), **effective-input content hashes & early cutoff** (ADR 0003), **immutable versions with current pointers** (ADR 0007), and **manual overrides** (ADR 0006).

---

## Summary Comparison

| System | Core State | Invalidation Direction | Early Cutoff | Absent Inputs | Persistence | Who Executes |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **Salsa** | Monotonic `Revision`, memo (`value`, `verified_at`, `changed_at`, `deps`), `Durability` | Top-down (demand-driven red-green) | Backdating (`changed_at` unchanged if `new == old`) | Value-level (`Option<T>` / empty input) | In-memory (disk persistence not built in) | Engine invokes pure Rust query fns |
| **Adapton** | Demanded Computation Graph (DCG): thunks + clean/dirty edges | Push dirty flags down, pull clean/recompute on demand | Value equality on forced thunk stops cleaning propagation | Value-level (`Option<T>`) | In-memory | Engine forces thunks |
| **Jane Street Incremental** | Static/dynamic DAG with topological `height`, `recompute_id`, `change_id`, `recompute_heap` | Bottom-up push via min-height heap during `stabilize()` | Configurable cutoff (`phys_equal` by default) stops parent enqueuing | Value-level (`Option<T>`) | In-memory | Engine runs `map`/`bind` callbacks |
| **Shake / Build Systems à la Carte** | Persisted trace store: `(key, value_hash, [(dep_key, dep_hash)])` | Top-down suspending scheduler + verifying trace check | Built in: if rebuilt output hash equals old hash, downstream traces still verify | Explicit oracle / `doesFileExist` dep recorded as trace entry | Persisted binary DB (`.shake.database`) | Engine runs rule actions (or delegates to tools) |
| **Bazel Skyframe** | `SkyKey -> NodeEntry` (`SkyValue`, forward deps, reverse deps, dirty state) | Bottom-up dirtying + top-down re-evaluation with change pruning | Change pruning ("resurrection"): unchanged `SkyValue` restores clean state | First-class missing `FileStateValue` / `DirectoryListingStateValue` | Mostly in-memory daemon + action cache on disk/remote | Engine invokes `SkyFunction`s |
| **Buck2 DICE** | Versioned dynamic graph (`Key -> Value` + dep edges) | Bottom-up reverse-dep invalidation + async top-down eval | Value equality skips recomputing dependents | Modeled as explicit `Result`/missing value nodes | In-memory daemon (remote execution cache for actions) | Engine executes async `Key::compute` on Tokio |
| **Differential Dataflow / DBSP** | Streams / Z-sets of `(record, time, weight)` diffs + maintained operator state | Push diffs forward through dataflow circuit ($Q^\Delta = D \circ Q \circ I$) | Exact algebraic cancellation (`+1` and `-1` cancel to `0` diff) | Absence = multiplicity `0` in Z-set | In-memory / checkpointed operator state | Engine executes relational/stream operators |
| **Nix / Turborepo** | Content/input hashes of derivation or task inputs -> cached artifact store | Bottom-up hash computation -> cache lookup | Content-addressed outputs (Nix CA / Turborepo input hash) cut off when output hash matches | Missing file changes directory/input hash or fails eval | Content-addressed store (local + remote cache) | Orchestrator shells out to build commands |

---

## 1. Salsa (rust-analyzer)

**Primary sources:** [Salsa Book — The "red-green" algorithm](https://salsa-rs.github.io/salsa/reference/algorithm.html), [salsa-rs/salsa repository](https://github.com/salsa-rs/salsa).

### Core data structures
- A single global monotonic **`Revision`** (`R1`, `R2`, ...) incremented whenever an input is mutated.
- Each **input** stores its value, `changed_at: Revision`, and a **`Durability`** level (`LOW`, `MEDIUM`, `HIGH`). The DB tracks `last_changed_revision[durability]`.
- Each **tracked function (memo)** stores:
  - `value`
  - `verified_at: Revision` (last revision where we confirmed this memo is valid)
  - `changed_at: Revision` (last revision where `value` actually changed)
  - `durability: Durability` (minimum durability of its transitive inputs)
  - `dependencies: Vec<DepKey>` (ordered list of queries read during its last execution)

### Invalidation algorithm (red-green)
1. When a query `Q` is requested in revision `R`:
   - If `memo.verified_at == R`, return cached `value` immediately (green).
   - Fast path via **durability**: if `last_changed_revision[memo.durability] <= memo.verified_at`, bump `memo.verified_at = R` and return cached `value` without walking dependencies.
   - Otherwise, walk `memo.dependencies` in recorded order: for each dep `D`, recursively ensure `D` is up to date in `R` (`maybe_changed_after(D, memo.verified_at)`).
   - If **no** dependency has `D.changed_at > memo.verified_at`, bump `memo.verified_at = R` and return cached `value`.
   - If **any** dependency changed (red), re-execute `Q`, recording its new dependency list.
2. **Backdating (early cutoff):** After re-executing `Q`, compare `new_value == old_value`. If equal, keep the old `changed_at` (backdate it) and set `verified_at = R`. Dependents of `Q` will see `Q.changed_at <= their.verified_at` and skip recomputation.
3. **Absent inputs:** Represented inside domain values (e.g., `Option<T>` or empty map) read via an input query; changing `None -> Some(x)` increments the input's `changed_at`.
4. **Persistence & execution:** In-memory only; engine directly invokes pure Rust query functions (`&dyn Db`).

```rust
struct Memo<V> {
    value: V,
    verified_at: Revision,
    changed_at: Revision,
    durability: Durability,
    deps: Vec<QueryKey>,
}

fn fetch(db: &Db, key: QueryKey) -> Value {
    let r = db.current_revision;
    if let Some(memo) = db.memos.get(&key) {
        if memo.verified_at == r {
            return memo.value.clone();
        }
        if db.last_changed_for(memo.durability) <= memo.verified_at {
            memo.verified_at = r;
            return memo.value.clone();
        }
        let mut any_dep_changed = false;
        for &dep in &memo.deps {
            if maybe_changed_after(db, dep, memo.verified_at) {
                any_dep_changed = true;
                break; // stop early: order matters for dynamic deps
            }
        }
        if !any_dep_changed {
            memo.verified_at = r;
            return memo.value.clone();
        }
    }
    // Re-execute while recording deps read during execution
    let (new_val, new_deps, min_dur) = execute_and_record(db, key);
    let changed_at = match db.memos.get(&key) {
        Some(old) if old.value == new_val => old.changed_at, // backdate!
        _ => r,
    };
    db.memos.insert(key, Memo {
        value: new_val.clone(),
        verified_at: r,
        changed_at,
        durability: min_dur,
        deps: new_deps,
    });
    new_val
}
```

**Fit for FactsLib:** Backdating is directly analogous to FactsLib's early cutoff (ADR 0003). However, Salsa's global in-memory `Revision` counter and synchronous engine-invoked callbacks clash with ADR 0005 (host executes) and ADR 0009 (staleness derived from persisted state alone, resilient to crashes and external edits).

---

## 2. Adapton

**Primary source:** Matthew A. Hammer et al., [*ADAPTON: Composable, Demand-Driven Incremental Computation* (PLDI 2014)](https://matthewhammer.org/adapton/adapton-pldi2014.pdf).

### Core data structures
- **Demanded Computation Graph (DCG):** Nodes are mutable input cells (`ref`) or memoized thunks (`thunk`).
- Directed dependency edges `u -> v` ("`u` forced `v`"), each annotated with a boolean **`dirty`** flag and the observed value of `v`.
- Reverse edges (`dependents`) from `v` back to `u` so edits can propagate dirty marks.

### Invalidation algorithm (dirtying + demand-driven cleaning)
1. **Dirtying (push on input edit):** When an input cell changes, walk reverse edges and mark every reachable edge `dirty = true`, stopping whenever an edge is already dirty. No recomputation happens yet.
2. **Cleaning (pull on demand):** When an outer observer demands thunk `u`:
   - Inspect `u`'s outgoing edges in order.
   - If an edge `u -> v` is `dirty`, clean `v` recursively and compare `v`'s new value against the value previously observed on that edge.
   - If equal, mark the edge clean and continue (**early cutoff**).
   - If different, drop `u`'s remaining old edges and re-execute `u`'s thunk from scratch, recording fresh edges.
3. **Absent inputs:** Modeled as normal values (e.g., `Option`) inside cells/thunks.
4. **Persistence & execution:** In-memory; engine forces thunks on demand.

```rust
struct Edge { target: NodeId, observed_val: Value, dirty: bool }

fn dirty(dcg: &mut Dcg, node: NodeId) {
    for (parent, edge_idx) in dcg.reverse_edges(node) {
        let edge = &mut dcg.nodes[parent].edges[edge_idx];
        if !edge.dirty {
            edge.dirty = true;
            dirty(dcg, parent);
        }
    }
}

fn force(dcg: &mut Dcg, node: NodeId) -> Value {
    let edges = dcg.nodes[node].edges.clone();
    for (i, edge) in edges.iter().enumerate() {
        if edge.dirty {
            let current = force(dcg, edge.target);
            if current == edge.observed_val {
                dcg.nodes[node].edges[i].dirty = false; // early cutoff
            } else {
                return recompute_node(dcg, node);
            }
        }
    }
    dcg.nodes[node].cached_value.clone()
}
```

**Fit for FactsLib:** Notice how Adapton's dirty bit is a *cache* of "potentially affected" — exactly the distinction FactsLib draws between **frontier** and **potentially affected** (GLOSSARY.md). Storing dirty bits as the source of truth violates ADR 0009, but Adapton's "verify observed value per edge before recomputing" is clean and maps well to verifying traces.

---

## 3. Jane Street Incremental

**Primary sources:** [`janestreet/incremental` `incremental_intf.ml`](https://github.com/janestreet/incremental/blob/master/src/incremental_intf.ml), [Jane Street Blog — Introducing Incremental](https://blog.janestreet.com/introducing-incremental/).

### Core data structures
- A DAG of **nodes** (`Var`, `Map`, `Bind`, `Observer`, etc.). Each node stores:
  - `value`, `recompute_id` (stabilization number when last computed), `change_id` (stabilization number when `value` last changed)
  - `height: u32` (topological height: strictly greater than all its children)
  - `children` (dependencies) and `parents` (necessary dependents — only nodes reachable from an `Observer`)
- **`recompute_heap`**: min-heap of stale necessary nodes ordered by `height`.
- **`adjust_heights_heap`**: dynamically repairs heights when `bind` introduces new edges.

### Invalidation algorithm (`stabilize`)
1. Mutating a `Var` marks it changed and pushes its necessary parents onto `recompute_heap`.
2. `stabilize()` pops the node with the **smallest `height`** (guaranteeing all its children are already up to date — zero glitching, each node computed at most once):
   - Recompute the node.
   - Compare new value against old value using the node's cutoff predicate (default `phys_equal`).
   - If changed, update `change_id` and push its necessary `parents` onto `recompute_heap`. If unchanged, stop (**early cutoff**).
3. When a `bind` left-hand side changes, nodes created inside the old right-hand side are invalidated and detached from parents.
4. **Absent inputs:** Represented as values (`'a option`).
5. **Persistence & execution:** Strictly in-memory; engine invokes OCaml callbacks synchronously inside `stabilize()`.

```rust
fn stabilize(state: &mut State) {
    state.stabilization_num += 1;
    while let Some(node_id) = state.recompute_heap.pop_min_height() {
        let node = &mut state.nodes[node_id];
        let old_val = node.value.clone();
        let new_val = (node.compute_fn)(&state.nodes);
        node.recompute_id = state.stabilization_num;
        if !(node.cutoff)(&old_val, &new_val) {
            node.value = new_val;
            node.change_id = state.stabilization_num;
            for &parent in &node.necessary_parents {
                state.recompute_heap.insert(parent, state.nodes[parent].height);
            }
        }
    }
}
```

**Fit for FactsLib:** Height-ordered topological scheduling guarantees each fact is recomputed at most once per wave (relevant to staged execution in Issue #10). Otherwise, Incremental's in-memory observer graph and synchronous `bind` callbacks are built for sub-millisecond UI/trading loops, not durable host-executed jobs.

---

## 4. Shake and *Build Systems à la Carte*

**Primary sources:** Andrey Mokhov, Neil Mitchell, Simon Peyton Jones, [*Build Systems à la Carte* (ICFP 2018)](https://www.microsoft.com/en-us/research/wp-content/uploads/2018/03/build-systems-a-la-carte.pdf); [Shake Build System docs](https://shakebuild.com/).

### Core concepts (the two-axis framework)
*Build Systems à la Carte* decomposes every build engine into two orthogonal choices:
1. **Scheduler** (order of work): *Topological* (static deps only), *Restarting* (Excel), or *Suspending* (Shake, Bazel, Buck2 — suspends a task when it demands an unbuilt dep).
2. **Rebuilder** (how staleness is decided):
   - **Dirty bit** (Make, Excel): hard to support early cutoff cleanly.
   - **Verifying traces (Shake):** Persist a trace `(key, value_hash, deps: Vec<(dep_key, dep_hash)>)` for each built key. To check if `key` is up to date, verify whether there is a stored trace matching `key`'s current `value_hash` whose recorded `dep_hash`es all equal the current hashes of those `dep_key`s.
   - **Constructive traces (Bazel remote cache, CloudBuild):** Like verifying traces, but the trace store also holds the resulting output *value* so a matching trace can restore outputs without running the task (enabling shared/cloud caches).
   - **Deep constructive traces (Nix, Buck):** Store hashes of *terminal* inputs rather than direct dependencies (faster lookup, but loses early cutoff on intermediate outputs unless combined with content-addressed outputs).

### Invalidation algorithm (Verifying Traces — Shake)
1. Look up `key`'s stored trace `(recorded_output_hash, deps)` in the persisted database.
2. For each `(dep_key, recorded_dep_hash)` in `deps`:
   - Ensure `dep_key` is up to date and get its current hash `current_dep_hash`.
   - If `current_dep_hash != recorded_dep_hash`, the trace fails verification -> rebuild `key`.
3. If all recorded deps match their current hashes (and `key`'s current output still matches `recorded_output_hash`), `key` is **clean** — skip rebuilding.
4. **Early cutoff:** Built in. If a dependency rebuilds but produces the exact same `current_dep_hash`, downstream verifying traces still match and never rebuild.
5. **Absent inputs:** Handled naturally by recording an observation/oracle dependency (e.g., `DoesExist(path) -> hash(false)`). When the file appears, its hash changes to `hash(true)`, invalidating the trace.
6. **Persistence & execution:** Persisted database (`.shake.database`) survives restarts; Shake itself executes Haskell `Action`s, but the **verifying-trace data model is completely decoupled from who executes the task**.

```rust
struct VerifyingTrace {
    key: FactKey,
    rule_version: u32,
    output_hash: Hash,
    deps: Vec<(DepSite, Hash)>, // includes Hash::ABSENT for missing inputs
}

fn is_trace_valid(store: &Store, trace: &VerifyingTrace, current_rule_ver: u32) -> bool {
    if trace.rule_version != current_rule_ver {
        return false;
    }
    trace.deps.iter().all(|(dep_site, recorded_hash)| {
        store.current_hash_for(dep_site) == *recorded_hash
    })
}
```

**Fit for FactsLib:** **Strongest match in the literature.** Verifying traces map almost 1-to-1 onto FactsLib's ADRs:
- Persisted state alone decides staleness (ADR 0009).
- Effective-input content hashes + rule versions give early cutoff (ADR 0003).
- Absence is just a recorded hash/sentinel in `deps` (ADR 0003).
- No global revision counter required; survives crashes, rescans, and external edits (ADR 0004).
- Works cleanly when the **host** executes the job and commits the new version + trace back to the engine (ADR 0005).

---

## 5. Bazel Skyframe & Buck2 DICE

**Primary sources:** [Bazel Documentation — Skyframe](https://bazel.build/reference/skyframe), [Buck2 — Introduction to Modern DICE](https://buck2.build/docs/insights_and_knowledge/modern_dice/), [facebook/buck2 `dice/docs/index.md`](https://github.com/facebook/buck2/blob/main/dice/dice/docs/index.md).

### Bazel Skyframe
- **Data model:** Immutable `SkyKey` and `SkyValue` nodes in a DAG; `SkyFunction`s compute `SkyValue` from dependencies requested via `env.getValue(depKey)`. If a dependency isn't ready, `getValue` returns `null`, the `SkyFunction` returns `null`, and Skyframe restarts it once deps finish (supporting dynamic, multi-pass dependencies such as symlinks).
- **Invalidation:** **Bottom-up dirtying** from changed leaf nodes (`FileStateValue`, `DirectoryListingStateValue`) along reverse edges, marking transitively reachable nodes dirty. On evaluation, Skyframe re-checks dirty nodes top-down.
- **Early cutoff (change pruning):** If a dirty node's deps are re-evaluated and all equal their previous `SkyValue`s (or if rebuilding the node produces an equal `SkyValue`), Skyframe **resurrects** the node as clean without rebuilding its dependents.
- **Absent inputs:** First-class `FileStateValue` representing a non-existent file; when created, that leaf node changes and dirties dependents.
- **Persistence & execution:** Graph lives in a long-running JVM daemon; external action outputs are cached by input digest on disk/remotely. Engine invokes `SkyFunction`s.

### Buck2 DICE (Distributed Incremental Computation Engine)
- **Data model:** Single unphased, dynamic (monadic) computation graph of `Key -> Value` in Rust, executed in parallel on Tokio.
- **Invalidation:** Leaf invalidations mark reverse dependencies in a new graph version; subsequent async `ctx.compute(&key)` calls lazily re-verify/recompute along the demanded subgraph and deduplicate concurrent requests.
- **Early cutoff:** Equal recomputed values prevent downstream recomputation.
- **Persistence & execution:** In-memory daemon graph (remote execution/action cache for build actions); engine drives async Rust `Key::compute` functions.

```rust
// Skyframe-style bottom-up dirtying + change-pruning check
fn dirty_bottom_up(graph: &mut Graph, changed_leaves: &[Key]) {
    let mut queue: VecDeque<Key> = changed_leaves.iter().copied().collect();
    while let Some(k) = queue.pop_front() {
        if graph.mark_dirty(k) {
            for rdep in graph.reverse_deps(k) {
                queue.push_back(rdep);
            }
        }
    }
}

fn eval_with_change_pruning(graph: &mut Graph, k: Key) -> Value {
    if !graph.is_dirty(k) {
        return graph.value(k);
    }
    let old_deps = graph.recorded_deps(k);
    let any_dep_changed = old_deps.iter().any(|(dk, old_v)| {
        eval_with_change_pruning(graph, *dk) != *old_v
    });
    if !any_dep_changed {
        graph.mark_clean(k); // change pruning / resurrection!
        return graph.value(k);
    }
    let (new_val, new_deps) = run_sky_function(graph, k);
    graph.update(k, new_val.clone(), new_deps);
    new_val
}
```

**Fit for FactsLib:** Skyframe's distinction between `dirty` (potentially affected) and actually needing recomputation after checking direct deps maps cleanly to FactsLib's **frontier vs. potentially affected** query model. Its first-class missing-file values also validate modeling absence explicitly. However, both Skyframe and DICE are in-memory daemons that own execution.

---

## 6. Differential Dataflow & DBSP

**Primary sources:** Frank McSherry et al., [*Differential Dataflow* (CIDR 2013)](https://www.cidrdb.org/cidr2013/Papers/CIDR13_Paper111.pdf); Mihai Budiu et al., [*DBSP: Automatic Incremental View Maintenance for Rich Query Languages* (arXiv:2203.16684)](https://arxiv.org/abs/2203.16684).

### Core data structures
- **Z-sets (DBSP) / Multisets of differences (Differential Dataflow):** A collection is a map `record -> integer weight` (e.g., `+1` insertion, `-1` deletion, `0` absent).
- A **stream** is a sequence of Z-sets over discrete logical timestamps $t \in \mathbb{N}$ (or partially ordered timestamps in Differential Dataflow, enabling nested iterative loops).
- Operators are composed into a static **dataflow circuit** with differentiation ($D$) and integration ($I$) operators: any query $Q$ is incrementalized mechanically as $Q^\Delta = D \circ Q \circ I$.

### Invalidation algorithm
- There is no "staleness check" or "re-run from scratch": input deltas $\Delta x$ are pushed through incrementalized operators ($map$, $filter$, $join$, $aggregate$).
- For linear operators, $L^\Delta(\Delta x) = L(\Delta x)$. For bilinear operators like join, $(a \bowtie b)^\Delta = (\Delta a \bowtie \Delta b) + (\Delta a \bowtie I(b)) + (I(a) \bowtie \Delta b)$.
- **Early cutoff:** Exact algebraic cancellation — if a change produces `+1` and `-1` on the same output tuple, the output delta is empty (`0`) and downstream operators receive nothing.
- **Absent inputs:** Weight `0` in the Z-set.
- **Persistence & execution:** Operator state is maintained in memory (or checkpointed); the engine itself must execute all relational/algebraic operators.

```rust
// DBSP-style Z-set delta propagation for a linear operator (e.g., filter/map)
type ZSet<T> = HashMap<T, i64>; // weight 0 omitted

fn step_map<A, B: Eq + Hash>(delta_in: &ZSet<A>, f: impl Fn(&A) -> B) -> ZSet<B> {
    let mut delta_out: ZSet<B> = HashMap::new();
    for (rec, &weight) in delta_in {
        let out = f(rec);
        *delta_out.entry(out).or_insert(0) += weight;
    }
    delta_out.retain(|_, w| *w != 0); // algebraic early cutoff
    delta_out
}
```

**Fit for FactsLib:** **Poor fit for the core engine.** FactsLib's host derivations are opaque, side-effecting, non-algebraic jobs (OCR, LLM extraction, PDF splitting, ZIP packaging — ADR 0002, ADR 0005). You cannot differentiate an OCR call into $\Delta(\text{OCR})$. Differential dataflow / DBSP only apply if the engine owns a relational query language.

---

## 7. Content-Hash Systems (Nix & Turborepo)

**Primary sources:** [Nix Reference Manual — Input-addressing derivation outputs](https://nix.dev/manual/nix/2.34/store/derivation/outputs/input-address.html), [Nix Store Path Specification](https://releases.nixos.org/nix/nix-2.34.8/manual/protocols/store-path.html), [Turborepo Caching / Task Graph](https://github.com/vercel/turborepo/issues/4592).

### Core data structures & invalidation
- **Nix (input-addressed):** Every build step is a `.drv` file specifying its builder, env, and input store paths. The output store path is a hash of the derivation and its transitive inputs (quotient hashing). If `/nix/store/<hash>-name` exists, skip the build; otherwise build it.
  - *Limitation:* Input-addressed Nix has **no early cutoff** — changing a comment in a C source changes its hash, which changes the `.o` path, which changes the downstream linker derivation hash.
  - *Nix content-addressed (CA) derivations* fix this by hashing the actual produced output and mapping `(drv_hash -> output_content_hash)` in a realization table, restoring early cutoff.
- **Turborepo:** Computes a deterministic hash for each task from its declared `inputs` (file contents), `env` variables, `turbo.json` config, and hashes of upstream `dependsOn` tasks. Checks local/remote cache for `<task_hash>`; on hit, replays logs and restores `outputs`; on miss, executes the command and caches outputs.
- **Absent inputs:** A missing file either changes the hashed file list or fails evaluation.
- **Persistence & execution:** Content-addressed local/remote cache; orchestrator shells out to external build commands.

```rust
fn run_content_hashed_task(cache: &Cache, task: &Task) -> Hash {
    let mut hasher = Hasher::new();
    hasher.update(&task.rule_version.to_le_bytes());
    for input_hash in task.resolved_input_hashes() {
        hasher.update(&input_hash);
    }
    let cache_key = hasher.finalize();
    if let Some(cached_output_hash) = cache.get(&cache_key) {
        return cached_output_hash;
    }
    let output_hash = execute_task(task);
    cache.put(cache_key, output_hash);
    output_hash
}
```

**Fit for FactsLib:** Content hashing of inputs/projections is essential (ADR 0003), and content-addressed output hashes give early cutoff. Pure input-addressing (like classic Nix) is *not* enough on its own because FactsLib explicitly wants early cutoff when a re-run produces identical effective output, plus manual overrides where a user replaces a derived fact without changing its upstream inputs (ADR 0006).

---

## 8. Simplest Hand-Rolled Version for FactsLib

Combining **verifying traces** (Shake / *Build Systems à la Carte*) with FactsLib's **immutable versions + current pointers** (ADR 0007), **host-driven frontier planning** (ADR 0005), **persisted-state staleness** (ADR 0009), and **overrides/drift** (ADR 0006) yields a remarkably small core algorithm:

### Persisted data model
1. **`FactVersion`** (immutable): `(version_id, scope_id, fact_kind, logical_key, rule_version, origin: Computed | Override | External, content_hash, field_hashes: Map<FieldName, Hash>)`
2. **`CurrentPointer`**: `(scope_id, fact_kind, logical_key) -> Option<version_id>` (`None` = retracted / absent)
3. **`RecordedDep`** (for each computed `version_id`): `(consumer_version_id, dep_kind, dep_lookup_key, projection: All | Fields(Vec<FieldName>), observed_version_id: Option<VersionId>, observed_hash: Hash)` (where `observed_version_id == None` and `observed_hash == ABSENT_HASH` records an observed absence)

### Computing the Frontier and Potentially Affected (from persisted state alone)

```rust
enum Staleness {
    Clean,
    /// Direct input's effective hash or rule_version differs from what was recorded.
    Frontier,
    /// Direct inputs still match, but at least one upstream fact is Frontier or PotentiallyAffected.
    PotentiallyAffected,
    /// Current version is a manual Override whose upstream inputs changed -> emit DriftRecord.
    OverrideDrift,
}

fn compute_staleness(store: &dyn Storage, scope: ScopeId, rules: &RuleRegistry) -> Map<SlotKey, Staleness> {
    let mut direct_stale: Set<SlotKey> = Set::new();
    let mut override_drift: Set<SlotKey> = Set::new();
    let mut reverse_edges: Map<SlotKey, Vec<SlotKey>> = Map::new();

    // 1. Single pass over current derived versions in this scope: verify each trace.
    for (slot, version) in store.current_versions(scope) {
        let deps = store.recorded_deps(version.id);
        let mut any_input_changed = version.origin == Origin::Computed
            && version.rule_version != rules.current_version(slot.kind);

        for dep in &deps {
            reverse_edges.entry(dep.target_slot()).or_default().push(slot.clone());
            let current_hash = store.current_projected_hash(
                scope,
                dep.dep_kind,
                &dep.dep_lookup_key,
                &dep.projection,
            ); // returns ABSENT_HASH if no current pointer exists
            if current_hash != dep.observed_hash {
                any_input_changed = true;
            }
        }

        if any_input_changed {
            match version.origin {
                Origin::Override => { override_drift.insert(slot); }
                Origin::Computed => { direct_stale.insert(slot); }
                Origin::External => {}
            }
        }
    }

    // 2. BFS along reverse edges from `direct_stale` to find `PotentiallyAffected`.
    //    Note: overrides do NOT auto-propagate unless the host decides to replace them.
    let mut status: Map<SlotKey, Staleness> = Map::new();
    let mut queue: VecDeque<SlotKey> = VecDeque::new();
    for s in &override_drift {
        status.insert(s.clone(), Staleness::OverrideDrift);
    }
    for s in &direct_stale {
        status.insert(s.clone(), Staleness::Frontier);
        queue.push_back(s.clone());
    }
    while let Some(u) = queue.pop_front() {
        for downstream in reverse_edges.get(&u).into_iter().flatten() {
            if !status.contains_key(downstream) {
                status.insert(downstream.clone(), Staleness::PotentiallyAffected);
                queue.push_back(downstream.clone());
            }
        }
    }
    status
}
```

### How this behaves on the thesis scenario
- **Early cutoff on a projection:** An extraction re-runs and changes `Orientation`, while `StudentName`, `ThesisTitle`, and `Type` keep the same hashes. `assignment`'s `RecordedDep` only projects `{StudentName, ThesisTitle, Type}`. Its `current_projected_hash == dep.observed_hash`, so `assignment` stays `Clean` and never enters the frontier.
- **Missing-then-arriving input:** When `assignment` ran before a cover sheet existed, it recorded `(CoverSheet, thesis_key, All, None, ABSENT_HASH)`. When the cover sheet arrives, `current_projected_hash != ABSENT_HASH`, so `assignment` immediately enters the `Frontier`.
- **Crash recovery & full rescan:** Because `compute_staleness` reads only persisted `CurrentPointer`s, `FactVersion`s, and `RecordedDep`s, restarting after a crash or running a full directory rescan produces the exact same frontier (ADR 0004, ADR 0009).
- **Manual override:** If a user overrides `extraction`, its `origin` is `Override`. When the source PDF changes, `extraction` is flagged `OverrideDrift` (producing a queryable drift record) rather than overwritten, while downstream consumers depend on the override's `content_hash` normally.

---

## Recommendations for Issue #6 (Choosing the Invalidation Mechanism)

1. **Adopt Shake-style verifying traces over persisted content hashes** as the core invalidation mechanism. It is the only model that natively satisfies ADR 0003 (effective-input early cutoff + absence), ADR 0004 (full rescan == targeted notification), ADR 0005 (host executes), and ADR 0009 (staleness derived from persisted state).
2. **Borrow Skyframe's two-tier dirtying / change-pruning distinction** to separate **frontier** (verifying trace already failed against current persisted hashes) from **potentially affected** (downstream closure of the frontier, whose traces will be re-verified once the frontier flushes).
3. **Borrow Salsa's backdating insight** at flush time: if a host re-runs a frontier job and produces a new `FactVersion` whose effective content/field hashes match the previous current version, record the new version (with updated deps/rule_version) and point `CurrentPointer` to it — downstream verifying traces compare hashes, not version IDs, so propagation cuts off automatically.
4. **Skip:** global monotonic revision counters as source of truth (Salsa), mutable dirty bits as source of truth (Adapton/Make), synchronous in-memory callback DAGs (Jane Street Incremental/DICE), and algebraic Z-set circuits (DBSP/Differential Dataflow).
