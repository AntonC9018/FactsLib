---
status: accepted
---

# Text is read in place as UTF-8

In C#, a property is declared with its plain type, such as `AddProperty<string>` or
`AddProperty<byte[]>`, and read in place through `Accessor<T>`. It is an ordinary struct that says
where the value is in the engine's memory. Nothing is copied or converted until the host asks, with
`GetValue()` or `ToString()`. `GetRawUtf8()` gives the engine's own bytes of a text, and
`GetRawBytes()` those of a `byte[]`. Generated members give numbers and other small values as
themselves, and text, bytes, files and records as accessors.

## Considered Options

- **Return a `string`**: converts every value that is read, without the host asking for it.
- **Copy the text of each chunk into .NET memory**: makes spans safe forever, but copies text that
  may never be read.
- **Separate types for text and bytes, such as `Utf8Text`**: `AddProperty<string>` then had to be
  refused, so that the declared type was the type read, and optional text needed its own method. One
  generic accessor works the same way for every type.
- **Make the accessor a `ref struct`**: `Accessor<string>?` is not allowed, and `name is { }` is
  then true even when the name is missing. It also could not be kept in a field or a list.

## Consequences

- An `Accessor<T>` throws once its chunk has ended or its engine was disposed. Disposing the engine
  ends query results too, so that no memory of the engine outlives it. The host copies what it wants
  to keep.
- A span is not checked, and does not keep its memory alive. The host must not use it after its
  chunk ended, after its engine was disposed, or once nothing refers to the fact any more. This is
  the only way to read freed memory from C#.
- `GetValue` returns the declared type and `GetAccessor` reads it in place. Optional properties have
  their own id, `OptionalPropertyId<T>`, so optional text works like an optional number.
- `Set` and `EqualTo` take strings and spans directly, so there is no implicit conversion from
  `string`, which would hide a copy. Accessors have no `==` with a value.
- Conditions written as lambdas use the fact class, so they compare plain values. The engine
  translates equality and missing checks and copies nothing; other conditions run in C# on the
  materialized fact.
- Fact classes keep `string` and `byte[]`, since the object from `GetValue()` outlives the chunk.

Behaviour: [The C interface](../guide/21-c-interface.md),
[Declaring by hand](../guide/20-declaring-by-hand.md).
