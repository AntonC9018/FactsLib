# 8. Removal

Nothing is ever deleted from the history. A fact can stop being current in two ways: it is
retracted, or its job is orphaned.

## Retraction

A **retraction** is a version without content: it says the fact no longer applies.

- The host retracts an input fact, with `Retract` or by leaving it out of a `Rescan`.
- A job retracts an output by leaving it out of its new result. When `ion.pdf` shrinks from ten
  pages to eight, the new result of `split` retracts pages 9 and 10.
- A user retracts a derived fact [by hand](12-corrections.md), also with `Retract`.

A job that fails retracts nothing.

## Orphaned jobs

When `ion.pdf` is retracted, its `split` job has no anchor. The job is **orphaned**: it no longer
has to run, and its outputs are no longer current. The same goes for everything below it:

```mermaid
graph LR
    pdf[Pdf: retracted] --> split([split: orphaned]) --> page[Pages: not current]
    page --> classify([classify: orphaned]) --> c[Classifications: not current]
```

Only one row is written, the retraction of the PDF. Whether a derived fact is current is worked out
on every read, by following the anchors up to an input fact or a
[manual entry](12-corrections.md). So everything disappears at once, and if the same PDF comes
back, everything is current again without running a single job.

A rule that was removed from the code orphans all its jobs in the same way.

## What consumers see

A job that read a retracted fact sees "nothing found" and is stale. A student's ZIP is therefore
built again when one of the PDFs it used is gone.

Files of facts that are no longer current are removed from the published folder by
[publishing](10-publishing.md).

## What is saved

After `ion.pdf` is replaced by a file with eight pages:

| Version | Fact | Page | Image | Current | Retracted |
| --- | --- | --- | --- | --- | --- |
| 12 | 12 | `ion.pdf`, 9 | `e310…` | no | no |
| 40 | 12 | `ion.pdf`, 9 | | yes | yes |

"Current" here only marks the latest version of its job. For a derived fact, reading this column
alone is not enough: use the view that the engine makes for each kind
([chapter 19](19-storage.md)), which also leaves out orphans.

Next: [Files](09-files.md)
