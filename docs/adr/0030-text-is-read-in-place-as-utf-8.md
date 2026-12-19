---
status: accepted
---

# Text is read in place as UTF-8

In C#, a `string` property of a fact reads as `Utf8Text` and a `byte[]` property as `Bytes`. Both
are ordinary structs that say where the value is in the engine's memory, like an accessor. Nothing
is copied or converted until the host asks, with `ToString()` or `GetValue()`. `Span` gives the
engine's own bytes.

## Considered Options

- **Return a `string`**: converts every value that is read, without the host asking for it.
- **Copy the text of each chunk into .NET memory**: makes `Span` safe forever, but copies text that
  may never be read.
- **Make `Utf8Text` a `ref struct`**: `Utf8Text?` is not allowed, and `name is { }` is then true
  even when the name is missing. Expression trees cannot hold one, so conditions could not read a
  text property by its id.
- **Let `Facts.GetProperty` return a `string` in conditions only**: the same id would give two types.
  Comparing a `Utf8Text` with a `string` makes it unnecessary.

## Consequences

- A `Utf8Text` throws once its chunk has ended. A `Span` taken before is not checked, so the host
  must not use it after that. This is the only way to read freed memory from C#.
- The type given to `AddProperty<T>` is the type that is read. `string` does not compile there.
- `Set` and comparisons take strings and spans directly, so there is no implicit conversion from
  `string`, which would hide a copy.
- Fact classes keep `string` and `byte[]`, since the object from `GetValue()` outlives the chunk.

Behaviour: [The C interface](../guide/21-c-interface.md),
[Declaring by hand](../guide/20-declaring-by-hand.md).
