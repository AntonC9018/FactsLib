# 21. The C interface

The engine is written in Rust and used through the C functions in [facts.h](../api/facts.h). C#
programs can skip this chapter, except for the parts on memory and errors.

## A call

```c
FactsError *error = NULL;
FactsRun run;
FactsStatus status = facts_run_start(partition, &run, &error);
if (status != FACTS_OK) {
    FactsText message;
    facts_error_message(error, &message);
    fprintf(stderr, "%.*s\n", (int)message.length, (const char *)message.data);
    facts_error_free(error);
}
```

Every function returns 0 or an error code. A call checks all its arguments first, so one that fails
changes nothing. C functions block their caller. C# runs them on a background thread, since SQLite
has no async calls.

## Handles and objects

| | Handles, such as `FactsRun` | Objects, such as `FactsData` |
| --- | --- | --- |
| What | A number that refers to something in the engine | A pointer to memory |
| Threads | Any | `FactsData` any, the others one at a time |
| Using one after closing it | An error | Not allowed, like any freed pointer |

- Each handle and each saved id is a struct of its own, so passing a run where a chunk is expected
  does not compile.
- Closing the engine closes everything opened from it. Closing a handle waits for calls that are
  still using it.
- The layout of objects is hidden, so it can change without breaking hosts.
- Recording results does not wait for the database. Cancelling never waits.
- A host function that calls back into the engine gets an error instead of a deadlock.

## Errors

| Bits | Meaning |
| --- | --- |
| 31 | A bug in the engine |
| 16 to 23 | The category |
| 0 to 15 | The exact error |

Once released, a code never changes its meaning. If the engine hits a bug, it returns such a code,
and the engine handle must be opened again. The database stays consistent.

C# turns codes into exceptions: `ArgumentException`, `ObjectDisposedException`,
`OperationCanceledException` and `InvalidOperationException` where they fit, otherwise
`FactsException` with a `Code`.

Malformed input is an error: a null pointer with a length, invalid UTF-8, an unknown number. So is a
result that does not fit the job: an unknown attempt, a second result, a kind the rule does not
output, a wrong type, a missing key. A pointer to freed memory, or a length beyond the end of a
buffer, cannot be detected.

## Opening from C#

`Open` takes an ordinary `Microsoft.Data.Sqlite` connection string. C# passes the path, password,
open mode and timeout on as separate values. A setting the engine cannot follow, such as an
in-memory database, is an error. So is a password with a SQLite that cannot encrypt. The password
never appears in errors or logs.

## Generated code

A source generator writes the properties of accessors and the code that passes facts to the
engine. It needs C# 14.

- `[FactKind]` without a `[FactKey]` is a build error.
- The generated code is `internal` when the fact is `internal`.
- The generated code numbers the properties. The numbers are checked when the engine opens and never
  saved, so reordering properties is harmless.
- Other languages and tools can find a property by its name.
- A helper makes accessors from plain objects, so that job code can be tested without the engine.

## Memory in C#

- `job.Inputs` and the results of queries do not copy the data. Each is an `Accessor<T>`: a
  reference to the C# object that owns the engine's memory, and the position of the value. Reading
  one value takes about 3 ns.
- `GetValue()` builds the whole plain object, which holds ordinary strings and arrays.
- The memory is freed once nothing refers to it, so an accessor can never read freed memory.
- Ending a chunk makes its accessors throw.
- Accessors compare by content, so they work as keys of a dictionary.
- The lambda of a computed property is called through one native function. An exception in it
  becomes an error of the query.

### Text and bytes

A `string` property reads as `Utf8Text`, and a `byte[]` property as `Bytes`. Both are small structs
that only say where the value is, like an accessor:

```csharp
Utf8Text path = job.Inputs.Pdf.Path;       // nothing is copied
if (path == "ion.pdf")                     // compares without making a string
    Console.WriteLine($"Reading {path}");
ReadOnlySpan<byte> bytes = path.Span;      // the engine's own memory
string text = path.ToString();             // makes a string
```

- They can be optional, stored and used as keys of a dictionary, and throw once their chunk has
  ended.
- `Span` is the one thing here that is not checked. Do not use it after the chunk ended. The
  compiler already refuses to keep it across an `await`, in a field or in a lambda.
- For a query, use `Span` inside the body of the `await foreach`. If you keep facts for later, take
  it again each time, and keep the fact in use while you read it.

No C# method gives a `CancellationToken` a default value, so forgetting to pass one on does not
compile.
