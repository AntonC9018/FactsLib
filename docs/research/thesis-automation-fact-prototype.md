# What the `thesis_automation` Fact Prototype Actually Implements

Research note for [What does the thesis_automation fact prototype actually implement?](https://github.com/AntonC9018/FactsLib/issues/3) on the [Wayfinder map](https://github.com/AntonC9018/FactsLib/issues/1).

**Primary source audited:** [`AntonC9018/thesis_automation`](https://github.com/AntonC9018/thesis_automation) at commit [`5f7c1be09d977d460329a39da776045a8346750e`](https://github.com/AntonC9018/thesis_automation/tree/5f7c1be09d977d460329a39da776045a8346750e) (`master`). All line citations below link directly to that commit.

---

## Executive Summary

- **End-to-end status: nothing in `zip_package_utility/Facts/` executes today, and the directory does not compile.** The 10 files under `zip_package_utility/Facts/` (2,078 lines of C# plus 793 lines of SQLite DDL) are an unwired design prototype. Zero references to `FactDatabase` exist in `Program.cs`, `Registration.cs`, tests, or any live pipeline step.
- **What is concrete:**
  1. **Relational DDL** ([`sqlite_service_schema.sql`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/sqlite_service_schema.sql), 793 lines): a complete SQLite schema for runs, operations, fact types/fields, natural keys + exploded key components, selections/slots/providers/consumers, binding definitions, runtime bindings, and an event/effect-sourced status log.
  2. **Pipeline fact POCOs & fluent declarations** ([`DbUsage.cs`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Usage/DbUsage.cs), [`BuilderUsage.cs`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Usage/BuilderUsage.cs)): models all 11 fact types, 5 named selections, enum-indexed dependency sites, and 2 manual-override wrappers.
  3. **Document ingestion state machine** ([`FlowExample.cs:147-299`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Usage/FlowExample.cs#L147-L299)): concrete `(FactExistance, DocumentExistance)` switch for creating, suspending, restoring, and superseding `InputDocumentFact`s, delegating persistence to stubs.
  4. **BFS suspension planner** ([`StatusUpdate.cs:106-167`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/StatusUpdate.cs#L106-L167)): real C# graph traversal over `FactDbModel.Bindings`, though crippled by an inverted loop guard (see Broken Spots).
- **Model A vs. Model B:** The prototype **commits to Model A** (provider-equivalence comparison + silent rebinding via `binding_rebind_effect`) across `Functionality.cs`, `StatusUpdate.cs`, and `sqlite_service_schema.sql`, while **Model B** (dependency-observation hashing) survives only as unused fields (`CommonFactData.InputDependenciesHash`), an empty `HashBuilder`, and a dead `Dictionary<FactId, HashBuilder>` in `Functionality.cs`.
- **Legacy predecessor:** Outside `Facts/`, the earlier per-document dirty-flag system lives in [`ThesisReview/DocumentDatabase/Dirty.cs`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/ThesisReview/DocumentDatabase/Dirty.cs) (`DirtyDocumentsDb`, in-memory `HashSet<DocumentId>`) and [`DocumentDependencies.cs`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/ThesisReview/DocumentDatabase/DocumentDependencies.cs) (stubbed `DocumentDependenciesService`), documented in [`zip_package_utility/docs/decisions.md`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/docs/decisions.md) and [`domain.md`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/docs/domain.md).

---

## 1. File & Type Map

| File | Lines | Key Types | Status | Role |
| :--- | :---: | :--- | :--- | :--- |
| [`Facts/Impl/Builder.cs`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/Builder.cs) | 270 | `FactTypeCollectionBuilder`, `FactTypeBuilder<T>`, `SelectionDeclaration<TKey>`, `FactHelper<TFact,TDep>.DependencyBuilder`, `SlotSelectorBuilder<TKey>`, `HashBuilder`, `FactArrayHelper<...>`, `BuilderExtensions` | **No-op stub** | Fluent schema DSL; every method discards arguments and returns `this`/`new()`/`default!`. |
| [`Facts/Impl/Db.cs`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/Db.cs) | 297 | `Hash`, `RunId`, `Run`, `ProvenanceRuleVersion`, `RuleName`, `Creation`, `CreationMode`, `FactId`, `OptionalFactId`, `FactId<T>`, `OptionalFactId<T>`, `Fact<T>`, `FactRef<T>`, `CommonFactData`, `FactAccessor`/`<T>`, `OptionalFactAccessor`/`<T>`, `FactDb`, `FactLookup`, `NaturalKeyLookup<TKey,TFact>` | **Value wrappers + stubs** | Identity & accessor structs work; all `FactDb`, `Hash`, `NaturalKeyLookup`, and collection methods throw `NotImplementedException` (or `NotFiniteNumberException`). |
| [`Facts/Impl/DbModelImpl.cs`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/DbModelImpl.cs) | 203 | `FactDbModel`, `FactTypeInfo`, `ISelection`, `ISelectionBindingDefinition`, `ISelectionSlotDefinition`, `ISelectionProviderDefinition`, `ISelectionConsumerDefinition`, `IKeyDefinition`, `IKeySelector`, `IFactSelectionField`, `IInvalidationPolicy`, `IFieldModel` | **Interfaces + stubs** | Canonical glossary of selection/slot/binding vocabulary (lines 40–60); all concrete collections throw `NotImplementedException`. |
| [`Facts/Impl/Functionality.cs`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/Functionality.cs) | 293 | `GetDependentFactsQueryBuilder`, `QueryModel`, `ResolvedFact`, `INewSelectionBinding`, `InvalidatedFactCollection`, `IQuerySelectionBuilder`, `IFactLoader`, `Functionality` (`LoadPotentiallyInvalidatedFacts`, `InvalidateFacts`, `IsSelectionEqual`) | **Broken / non-compiling sketch** | Outlines two-phase candidate query (commented SQL) + Model A equivalence check; contains dead Model B hash dictionary and compile errors. |
| [`Facts/Impl/StatusUpdate.cs`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/StatusUpdate.cs) | 391 | `FactCurrentness`, `RetiredKeyBatch<TKey>`, `IFactSuspender`, `SuspensionPlan`, `FactSuspender`, `FactRestorer` | **Partial logic + design notes** | `CreatePlan` implements BFS over `model.Bindings` (with a bug); `SuspendKeys` and `RestoreFacts` are commented SQL; lines 253–390 design the event/effect model. |
| [`Facts/Impl/ListCache.cs`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/ListCache.cs) | 39 | `ListCache<T>`, `ListCacheScope<T>` | **Buggy helper** | Single-slot `List<T>` rent/return helper (unused; `Get()` forgets to null `_list`, tripping `Return()`'s assert). |
| [`Facts/Impl/sqlite_service_schema.sql`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/sqlite_service_schema.sql) | 794 | 26 SQLite tables + 19 indexes | **Complete DDL, unwired** | Full relational schema for facts, natural keys + components, selections/slots/bindings, domain events, effects, effect supersession, and effect resolution. |
| [`Facts/Usage/DbUsage.cs`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Usage/DbUsage.cs) | 146 | `INaturalKey<TKey>`, 11 fact POCOs, `OverridableThesisAssignment`, `OverridableThesisDocument<T>` | **Concrete data model** | Defines the exact payloads and typed `FactId<T>`/`OptionalFactId<T>` fields for the thesis pipeline. |
| [`Facts/Usage/BuilderUsage.cs`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Usage/BuilderUsage.cs) | 198 | `BuilderUsage` (`OverridableThesis`, `MapDocumentSlot`, `Test`) | **Non-compiling schema sketch** | Wires the 11 fact types onto the fluent builder; exposes the C#-to-SQL translation wall (`MapDocumentSlot`) and several slot-wiring bugs. |
| [`Facts/Usage/FlowExample.cs`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Usage/FlowExample.cs) | 301 | `FactAdder`, `RuleAnchorAttribute`, `ILinearLookup<T>`, `LazyInputDocumentData`, `FactUpdateBatchBuilder`, `IFactBatchExecutor`, `Helper.LoadDocuments` | **Concrete flow + stubs** | Walks filesystem documents vs. `InputDocumentFact`s to build a batch of new/suspended/restored facts, then calls `Functionality.InvalidateFacts`. |
| [`ThesisReview/DocumentDatabase/Dirty.cs`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/ThesisReview/DocumentDatabase/Dirty.cs) & [`DocumentDependencies.cs`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/ThesisReview/DocumentDatabase/DocumentDependencies.cs) | 120 | `DirtyDocumentsDb`, `DocumentDependenciesService` | **Legacy (pre-Facts)** | Per-document dirty bit set (`HashSet<DocumentId>`) and stubbed document-to-document dependency service. |

---

## 2. How Each Core Concept Is Implemented

### Facts, Versions & Current Pointers
- **Identity & metadata (`Db.cs:18-117`):**
  - Untyped `FactId(int)` and typed `FactId<TPayloadType>(FactId)` with sentinel `-1` for `OptionalFactId` / `OptionalFactId<T>`.
  - `CommonFactData` carries `CreatedAt`, `Creation(RuleName, ProvenanceRuleVersion, CreationMode { Procedural, Manual })`, `RunId`, `InputDependenciesHash`, `FullContentHash`, and mutable `FactCurrentness Currentness`.
- **Two conflicting current-pointer designs exist in the prototype:**
  1. **C# status-enum view (`StatusUpdate.cs:5-25`, `Db.cs:116, 262`):** Every fact version carries a `FactCurrentness` (`Current`, `Superceded`, `Suspended`, `Stale`, `PotentiallyStale`, `Retired`, `Invalid`), and `NaturalKeyLookup<TKey, TFact>.Get(key, currentness)` queries by natural key + status.
  2. **SQLite schema view (`sqlite_service_schema.sql:150-220, 571-793`):** The `fact` table has **no** `currentness` column, **no** `hash` columns, and **no** `natural_key -> current_fact_id` pointer table. Instead:
     - **Selection slots hold explicit current pointers:** `selection_slot(id, selection_id, selection_key BLOB, selected_fact_id INTEGER)` ([lines 204–220](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/sqlite_service_schema.sql#L204-L220)). `selected_fact_id` is nullable when no provider currently supplies a fact (modeling absence on a slot).
     - **Fact lifecycle is event/effect-sourced:** `domain_event` (5 subtypes: `fact_added_event`, `fact_availability_change_event`, `fact_staleness_requested_event`, `key_component_availability_change_event`, `natural_key_availability_change_event`) produces `effect` rows (4 subtypes: `supersession_effect`, `binding_rebind_effect`, `availability_effect`, `staleness_effect`), which are later closed by `effect_supersession` or `effect_resolution`.

### Selections, Slots, Providers, Consumers & Bindings
Defined conceptually in [`DbModelImpl.cs:40-60`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/DbModelImpl.cs#L40-L60) and relationally in [`sqlite_service_schema.sql:178-414`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/sqlite_service_schema.sql#L178-L414):
- **Selection (`selection`):** A named lookup channel typed by `selection_key_type_id` (e.g., `scannedImage: DocumentId`, `scannedPage: ScannedThesisDocumentKey`, `assignedThesis: ThesisId`).
- **Selection slot (`selection_slot`):** One concrete runtime key instance `(selection_id, selection_key BLOB)` pointing to `selected_fact_id?`.
- **Provider (`selection_provider`):** Associates a `selection_slot_id` with a `provider_type_id` (multiple fact types can provide into the same slot).
- **Consumer (`selection_consumer`):** `(selection_id, consumer_type_id, selection_field_id)` — the field on a consumer fact that holds the bound `FactId`/`OptionalFactId`.
- **Binding definition (`binding_definition`):** Type-level edge `(selection_consumer_id, provider_type_id)` owning `invalidation_policy` (`'ALWAYS'` or `'ON_PROVIDER_FIELDS'`) plus child rows in `binding_definition_observed_provider_field`.
- **Runtime binding (`binding`):** Concrete edge `(binding_definition_id, selection_provider_id, consumer_id)` with `UNIQUE(consumer_id, binding_definition_id)`. Notably, **manual overrides have no `binding` row** ([`sqlite_service_schema.sql:384`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/sqlite_service_schema.sql#L384)).

### Dependency Sites & Projections
- **Scalar dependency site:** `f.DependsOn(x => x.Field)` (required when `FactId<TDep>`, optional when `OptionalFactId<TDep>`, per [`Builder.cs:92`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/Builder.cs#L92)), chained with `.InvalidatedAlways()` / `.InvalidatedWhenAnyFieldChanges()` / `.InvalidatedWhenAnyOfTheseChange(x => new { ... })` and `.ConsumesCurrent(slot).Matching(...)`.
- **Enum-indexed dependency sites (`Builder.cs:122-268`):** `f.DependsOnEach(x => x.ScannedPages, item => item.AssignmentFact)` expands a fixed-size `OneForEachEnumMemberArray<TEnum, TItem>` into one dependency site per enum member (`Aviz`, `Formular`, `Declaration`, `TitlePageRo`, `TitlePageRu`), currying the enum index into `ItemContext(Fact, Item, Index, Db)` so `.Matching(c => new(c.Fact.ThesisAssignment.EffectiveThesisId, c.Index))` computes a distinct selection key per bucket.
- **Overridable dependency sites (`DbUsage.cs:107-135`):** `OverridableThesisAssignment` and `OverridableThesisDocument<TAssignmentFact>` pair an `OptionalFactId<TSource>` with an `Effective*Id`; `IsManual => !SourceFact.HasValue`.

---

## 3. Where Model A vs. Model B Live in Code

### Model A — Provider-Equivalence Comparison (Primary / Dominant in `thesis_automation`)
When a provider fact `P_old` is superseded by `P_new`, the engine loads both `P_old` and `P_new`, compares only the fields listed in the consumer's `IInvalidationPolicy`, and either marks the consumer stale or silently rebinds the consumer to `P_new`.

- **[`Functionality.cs:218-290`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/Functionality.cs#L218-L290):** `InvalidateFacts` iterates `potentiallyInvalidatedFacts.Selections`, fetches `(providers.New, providers.Existing)`, and calls `IsSelectionEqual(db, fieldSelector, providers)`, which checks `IsAlwaysInvalidated`, compares `new_.CommonData.FullContentHash != old_.CommonData.FullContentHash` for `IsInvalidatedOnAnyFieldChange`, and sketches a commented per-field loop (`field.Get(providers.New) != field.Get(providers.Existing)`). Lines 248–250 leave a TODO to clone non-invalidated consumers with updated provider IDs.
- **[`StatusUpdate.cs:264-276, 355-369`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/StatusUpdate.cs#L264-L276):** Specifies `superseded -> stale` rules for `ALWAYS` vs. `ON FIELDS`, introducing a "procedural resolution cause" that reroutes the consumer's field to `P_new` without marking the consumer stale when observed fields are equal.
- **[`sqlite_service_schema.sql:307-360, 648-666`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/sqlite_service_schema.sql#L307-L360):** Persists `binding_definition.invalidation_policy`, `binding_definition_observed_provider_field`, and `binding_rebind_effect(superseded_fact_id, replacement_fact_id)` plus `effect_supersession` for chaining consecutive silent rebinds (`A1 -> A2 -> A3`).

### Model B — Dependency-Observation Hashing (Vestigial / Abandoned Sketch)
When a consumer is computed, it hashes its effective observed inputs (stored alongside the consumer fact); on invalidation, the engine recomputes that hash from current providers and compares `new_hash != stored_hash`.

- **[`Db.cs:112-113`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/Db.cs#L112-L113):** `CommonFactData.InputDependenciesHash` and `FullContentHash`.
- **[`Builder.cs:114-120`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/Builder.cs#L114-L120):** Empty `HashBuilder` with `Append<T>(T val)`.
- **[`Functionality.cs:194-200, 210-214, 228`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/Functionality.cs#L194-L200):** Comments describe steps 5–7 ("Get previous hash... Compute the new hash... Compare old hash to new hash"), lines 210–214 allocate and populate `Dictionary<FactId, HashBuilder> _newHashes` (never read anywhere), and line 228 notes `// Instead, could construct the hash and check it against the stored dependency hash.`
- **[`FlowExample.cs:29-31`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Usage/FlowExample.cs#L29-L31):** `FactAdder.Add` leaves `InputDependenciesHash = new Hash()` (`// N/A`) and calls stubbed `Hash.GetFullFactHash(factData)` with the question `// Should this hash the ids?`.
- **Absent from SQLite:** `sqlite_service_schema.sql` stores zero hashes.

### Rust-ish Sketch: Model A (as prototyped) vs. Model B (verifying trace)

```rust
// Model A (what Functionality.cs + sqlite_service_schema.sql try to do):
// Requires loading old & new provider payloads + silent rebind bookkeeping.
fn check_model_a(store: &Store, consumer: FactId, binding: &BindingDef) -> Outcome {
    let old_p = store.bound_provider(consumer, binding.id);
    let new_p = store.current_slot_fact(binding.selection_id, binding.consumer_key(consumer));
    if old_p == new_p { return Outcome::Clean; }
    match binding.policy {
        Policy::Always => Outcome::Stale,
        Policy::OnProviderFields(fields) => {
            if fields_equal(store, old_p, new_p, fields) {
                // Must emit binding_rebind_effect (or clone consumer) to avoid re-checking.
                Outcome::SilentRebind { from: old_p, to: new_p }
            } else {
                Outcome::Stale
            }
        }
    }
}

// Model B (verifying trace aligned with FactsLib ADRs 0002, 0003, 0009):
// Host reports (dep_site, selection_key, observed_hash) per dependency;
// no SQL expression translation (e.g. MapDocumentSlot) and no silent rebind log.
struct DepObservation {
    site_id: DepSiteId,           // e.g. ScannedPages[Aviz] or ImageData
    selection: SelectionKey,      // e.g. (ThesisId(7), Bucket::Aviz)
    observed_hash: ContentHash,   // hash of projected fields, or ABSENT_HASH
}

fn is_stale_model_b(store: &Store, consumer: &FactVersion) -> bool {
    consumer.observations.iter().any(|obs| {
        let current_hash = store
            .current_projected_hash(obs.selection, obs.site_id)
            .unwrap_or(ABSENT_HASH);
        current_hash != obs.observed_hash
    })
}
```

---

## 4. Fact Graph of the `thesis_automation` Pipeline

Extracted directly from [`DbUsage.cs`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Usage/DbUsage.cs) and [`BuilderUsage.cs`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Usage/BuilderUsage.cs).

### Named Selections (`BuilderUsage.cs:49-53`)
1. `scannedImage : DocumentId`
2. `scannedPage : ScannedThesisDocumentKey` *(type not yet defined)*
3. `scannedPdf : DocumentId`
4. `thesisPdf : DocumentId`
5. `assignedThesis : ThesisId`

### All 11 Fact Types

| # | Fact Type | Natural Key | Dependencies (Field → Policy → Selection) | Provides Selection | Overrides |
| :-: | :--- | :--- | :--- | :--- | :--- |
| 1 | `InputDocumentFact` | `DocumentId` | *(root; optional `Source` ignored)* | `scannedImage` (NK), `thesisPdf` (NK) *(missing `scannedPdf`!)* | — |
| 2 | `PdfSplitExecutionFact` | `Pdf` | `SourceFact` → `Version` → `scannedPdf` | *(none)* | — |
| 3 | `SplitImageFact` | `(PageNumber, Execution.Pdf)` | `Execution` → `Always` → `scannedPdf` *(key/type mismatch)* | `scannedImage` (`OutputImage`) | — |
| 4 | `ScannedImageDataExtractionFact` | `Image` | `SourceImageFact` → `AnyField` → `scannedImage` (NK) | *(none — breaks #5)* | — |
| 5 | `ScannedImageThesisAssignmentFact` | `Image` | `ImageData` → `{StudentName, ThesisTitle}` → `scannedImage` *(wrong slot)*; `Thesis.SourceFact` → `AnyField` → `assignedThesis` (`EffectiveThesisId`) | `scannedPage` via `(EffectiveThesisId, MapDocumentSlot(db.Get(ImageData)))` | `Thesis` (`OverridableThesisAssignment`) |
| 6 | `ThesisPdfDataExtractionFact` | `Pdf` | `SourcePdfFact` → `Version` → `thesisPdf` (`Pdf`) | *(none — breaks #7)* | — |
| 7 | `ThesisPdfThesisAssignmentFact` | `Pdf` | `ThesisPdfData` → `{TitlePages}` → `thesisPdf` (NK); `Thesis` via `OverridableThesis(assignedThesis)` | `assignedThesis` *(accidental, via `OverridableThesis`!)* | `Thesis` (`OverridableThesisAssignment`) |
| 8 | `StudentThesisImportBatchFact` | `ImportedHash` | *(root)* | *(none)* | — |
| 9 | `StudentThesisImportRowFact` | `(StudentName, Group)` | `SourceId` → `ImportedHash` *(no selection)* | *(none)* | — |
| 10 | `StudentThesisAssignmentFact` | `Thesis` | `SourceId` (optional) → `Always` *(no selection)* | `assignedThesis` (`Thesis`) | `SourceId = Null` when manual |
| 11 | `CompletePackageFact` | `ThesisAssignment.EffectiveThesisId` | `ScannedPages[each ScannedThesisImageType].AssignmentFact` → `Image` → `scannedPage` `(EffectiveThesisId, Index)`; `ThesisPdf.AssignmentFact` → `Pdf` → `assignedThesis` (`EffectiveThesisId`); `ThesisAssignment` via `OverridableThesis(assignedThesis)` | `assignedThesis` *(accidental self-provide!)* | `ThesisAssignment`, `ThesisPdf`, each `ScannedPages[i]` |

### Pipeline Flow (Intended)

```text
[Workbook]
  StudentThesisImportBatchFact
    └─► StudentThesisImportRowFact
          └─► StudentThesisAssignmentFact ──(provides assignedThesis)──┐
                                                                       │
[Scanned PDFs & Images]                                                ▼
  InputDocumentFact ──► PdfSplitExecutionFact ──► SplitImageFact       │
         │                                               │             │
         └──────────────(provides scannedImage)──────────┘             │
                                 │                                     │
                                 ▼                                     │
                 ScannedImageDataExtractionFact                        │
                                 │                                     │
                                 ▼                                     │
                 ScannedImageThesisAssignmentFact ◄────────────────────┤
                                 │ (provides scannedPage:              │
                                 │  (ThesisId, ScannedThesisImageType))│
                                 ▼                                     ▼
                         CompletePackageFact ◄─────────────────────────┤
                                 ▲                                     │
[Thesis PDFs]                    │                                     │
  InputDocumentFact ──► ThesisPdfDataExtractionFact                    │
                                 │                                     │
                                 ▼                                     │
                   ThesisPdfThesisAssignmentFact ◄─────────────────────┘
```

### Rust-ish Sketch: The Three Dependency Shapes Present in This Graph

```rust
// 1. Scalar dependency (e.g., ThesisPdfDataExtractionFact -> InputDocumentFact)
// 2. Enum-indexed array dependency (CompletePackageFact.ScannedPages[5 buckets])
// 3. Overridable dependency (OverridableThesisAssignment / OverridableThesisDocument)
enum DepSite {
    Scalar { slot: &'static str, key: Vec<u8> },
    Indexed { slot: &'static str, index: u16, key: Vec<u8> },
    ManualOverride, // no upstream binding; tracked for drift if an automatic source exists
}
```

---

## 5. Known Broken Spots & Architectural Friction

### A. Compile Errors & Unimplemented Stubs
1. **Syntax error** in [`Functionality.cs:132`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/Functionality.cs#L132): `var selector = consumerField.(selection);` (missing member name).
2. **Missing API members** in [`Functionality.cs:133, 224`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/Functionality.cs#L133): `IQuerySelectionBuilder.AddKeySelector` and `INewSelectionBinding.GetFieldSetSelector()` do not exist.
3. **Missing type** `ScannedThesisDocumentKey` in [`BuilderUsage.cs:50`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Usage/BuilderUsage.cs#L50).
4. **Placeholder `default!` returns/fields** in [`Builder.cs:220, 233, 246, 263`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/Builder.cs#L220-L263) and [`BuilderUsage.cs:15-16`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Usage/BuilderUsage.cs#L15-L16) (`OverridableThesis`).
5. **Wrong exception type** in [`Db.cs:268, 275`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/Db.cs#L268-L275): `NaturalKeyLookup.Get` throws `NotFiniteNumberException()` (autocomplete typo for `NotImplementedException`).

### B. Logic Bugs in Prototype Code
6. **Inverted BFS loop guard** in [`StatusUpdate.cs:79`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/StatusUpdate.cs#L79): `AddedAnythingThisLevel => _previousLevelStart > _items.Count;` is always `false` (should be `_items.Count > _previousLevelStart`), so `FactSuspender.CreatePlan` stops after level 0.
7. **Null-null crash in `IsSelectionEqual`** ([`Functionality.cs:260-265`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/Functionality.cs#L260-L265)): checks `providers.New.HasValue != providers.Existing.HasValue`, then unconditionally dereferences `.Value`—throwing `InvalidOperationException` when both are absent.
8. **`ListCache<T>` assertion bug** ([`ListCache.cs:10-23`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Impl/ListCache.cs#L10-L23)): `Get()` never clears `_list`, so `Return()` always fails `Debug.Assert(_list is null)`.
9. **Timestamp-triggered false supersession & dropped `Creation`** in [`FlowExample.cs:171, 267-280`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Usage/FlowExample.cs#L267-L280): `MatchesExistingFact` returns `false` as soon as `DocumentUpdatedAt` differs (before hashing), so an untouched copy with a newer mtime creates a new `InputDocumentFact` version; `newDocumentsCreation` (line 171) is constructed and never passed to `builder.SetCreation(...)`.

### C. Graph Wiring & Design Friction (Directly Relevant to FactsLib Decisions)
10. **C#-to-SQL expression translation wall** ([`BuilderUsage.cs:29, 84-90`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Usage/BuilderUsage.cs#L84-L90)): `ScannedImageThesisAssignmentFact` computes its `scannedPage` key via a cross-fact DB lookup + C# helper `MapDocumentSlot(db.Get(x.ImageData))`, prompting the author's comment that duplicating C# helpers in SQL *"is not sustainable"*. This is the direct motivation for **FactsLib ADR 0002** (business rules and key computation stay in host code).
11. **Selection slot / provider type conflation** ([`BuilderUsage.cs:55-166`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Usage/BuilderUsage.cs#L55-L166)):
    - `scannedImage` is provided by `InputDocumentFact` and `SplitImageFact`, yet `ScannedImageThesisAssignmentFact` consumes `scannedImage` for its `ImageData` field of type `FactId<ScannedImageDataExtractionFact>` (which never provides `scannedImage`).
    - Same mismatch for `thesisPdf` (`InputDocumentFact` vs. `ThesisPdfDataExtractionFact`) and `scannedPdf` (never provided at all, yet consumed by both `PdfSplitExecutionFact` and `SplitImageFact`).
    - `OverridableThesis` ([`BuilderUsage.cs:25`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Usage/BuilderUsage.cs#L25)) calls `f.ProvidesCurrent(thesisAssignment, ...)`, causing consumers (`ThesisPdfThesisAssignmentFact`, `CompletePackageFact`) to register as providers of `assignedThesis` (making `CompletePackageFact` provide to itself).
    - `StudentThesisImportBatchFact -> StudentThesisImportRowFact -> StudentThesisAssignmentFact` omit selections entirely.
12. **Event/effect-sourced status vs. derived staleness:** `StatusUpdate.cs` and `sqlite_service_schema.sql` require 6 event tables, 5 effect tables, `effect_supersession`, and `effect_resolution` (plus a "healing" procedure) to maintain materialized status. FactsLib's **ADR 0009** explicitly rejects this complexity in favor of deriving staleness purely from persisted state.
13. **Schema-to-C# drift:** `sqlite_service_schema.sql` lacks `ON_ANY_FIELD`, `FullContentHash`, `InputDependenciesHash`, `RuleName`/`RuleVersion`/`CreationMode`, and any `natural_key -> current_fact_id` table; `FactArrayHelper` (`Builder.cs:153-171`) still uses outdated method names (`RecreateWhenAnythingChanges`, `SelectLatest`) instead of `Invalidated...`/`ConsumesCurrent`.
14. **Identity instability on re-split** ([`DbUsage.cs:44-48`](https://github.com/AntonC9018/thesis_automation/blob/5f7c1be09d977d460329a39da776045a8346750e/zip_package_utility/Facts/Usage/DbUsage.cs#L44-L48)): `SplitImageFact` keys downstream work by `OutputImage` (`DocumentId`) instead of image content hash, noted as a TODO because re-splitting a PDF allocates new image IDs even when pixels are unchanged.
