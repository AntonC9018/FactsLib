# 15. Computed properties

Conditions can only compare properties. To search by something calculated, declare a computed
property:

```csharp
// A property of the class. The engine calls the function, never the getter.
var kind = facts.Kind<Classification>();
kind.Computed(c => c.Slot, c => MapSlot(c.Type, c.Language), version: 1);

static Slot? MapSlot(DocType type, Language language) => (type, language) switch
{
    (DocType.Title, Language.Russian) => Slot.TitleRu,
    (DocType.Title, _) => Slot.TitleRo,
    _ => null,
};
```

```csharp
package.Lookup(inputs => inputs.TitlePage)
    .Where((inputs, classification) => classification.Slot == Slot.TitleRo);
```

Under a name alone, the id has the same type as for an ordinary property:

```csharp
OptionalPropertyId<Classification, Slot> slot =
    kind.Computed("Slot", c => MapSlot(c.Type, c.Language), version: 1);

package.Lookup(inputs => inputs.TitlePage)
    .Where((inputs, classification) => Facts.GetValue(classification, slot) == Slot.TitleRo);
```

Here `Classification` also has a `Language`. The value can be a property of the class, or exist only
under its name, as in the second form.

- The function gets only properties of the same fact. A private property is passed as its hash.
- It must always give the same result for the same arguments, and may run on several threads. The
  engine cannot check this.
- Null means no value. Conditions [compare it](06-lookups.md#missing-values) like the null of any
  property.
- An exception makes the query fail, with an error that names the fact and the function.
- The value can be used wherever a property is read, such as both sides of a condition, projections,
  picks and filters, but not in a key.

## When the function changes

Nothing is saved, so there is nothing to recalculate. The next query uses the new function, and
exactly the jobs whose answer changed are stale. If classification were a job output instead, every
change to the mapping would run OCR again.

Raise the version when the function changes. This does not make anything stale by itself. It lets
the engine name the function as the reason why a job is stale.

## How it works

SQLite calls your function while it runs the query. Two things follow:

- Even asking which jobs are stale needs the functions, so a tool without them cannot answer.
- Computed properties have no index in v1. A search first uses the other, indexed conditions, and
  calls the function for the rows that are left.

## What is saved

Only the declaration and its version.

Next: [Partitions](16-partitions.md)
