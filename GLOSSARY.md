# FactsLib

An engine that records facts and the dependencies between them, and works out what must be
recomputed after something changes.

## Language

**Fact**:
A recorded piece of data, either from an outside source (a file, a setting) or produced by a job
from other facts.

**Scope**:
A self-contained graph of facts that never depend on anything outside it, such as one year's thesis
batch. Writers in different scopes never conflict.

**Frontier**:
The facts that definitely have to be recomputed, because an input they actually read has changed.
_Avoid_: dirty set

**Potentially affected**:
Facts further downstream of the frontier that may or may not need recomputing, depending on what
recomputing the frontier produces.
_Avoid_: suspect, dirty

**Retraction**:
The statement that a fact no longer applies, so nothing is current in its place.
_Avoid_: deletion

**Override**:
A value a user sets by hand for a fact that would otherwise be computed.

**Drift record**:
A queryable report that something no longer matches what the engine recorded, such as an override
whose inputs changed or a generated output edited outside the engine. Each kind of drift is
distinguishable.
