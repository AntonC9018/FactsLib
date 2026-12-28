# 21. The C interface

The engine is written in Rust and used through C functions. C# programs can skip this chapter,
except for the parts on memory and errors.

The functions that exist are in [facts.h](../../crates/facts-ffi/include/facts.h), which is
generated from the Rust code. The others are still in a [draft](../api/facts.h). The comments in
`facts.h` use the tags of Doxygen, so that generators for other languages can read them.

## A call

```c
void print_version(const char *format, FactsSqliteVersion version) {
    uint32_t major = version.packed >> FACTS_SQLITE_VERSION_MAJOR_SHIFT;
    uint32_t minor = version.packed >> FACTS_SQLITE_VERSION_MINOR_SHIFT;
    printf(format, major, minor & FACTS_SQLITE_VERSION_PART_MASK);
}

FactsError error;
FactsSqliteSource source;
FactsSqliteVersion version;
switch (facts_sqlite_info(&source, &version, &error)) {
case FACTS_OK:
    print_version("SQLite %u.%u\n", version);
    break;
case FACTS_ERROR_SQLITE_TOO_OLD:
    print_version("SQLite %u.%u is too old\n", error.data.sqlite_too_old.found);
    break;
default:
    printf("%.*s\n", (int)error.message.length, (const char *)error.message.data);
}
```

Every function that can fail returns `FACTS_OK` or an error code. A call checks all its arguments
first, so one that fails changes nothing. The exception is [refusing an old
SQLite](19-storage.md#one-copy-of-sqlite), which stays for the rest of the process.

C functions block their caller. C# will run those that use a database on a background thread, since
SQLite has no async calls. `FactsSqlite.GetVersion()` blocks too: its first call loads the engine.
So does `CreateFile`, which only waits for the disk.

So the functions that create files do not use a database either. What they need from it is prepared
before: `facts_change_set_prepare_files` gives a change set the folder of its files, and
`facts_frontier_open` checks the files folder if the rule outputs a kind with a file.

## Handles and objects

| | Handles, such as `FactsRun` | Objects, such as `FactsData` |
| --- | --- | --- |
| What | A number that refers to something in the engine | A pointer to memory |
| Threads | Any | `FactsData` any, the others one at a time |
| Using one after closing it | An error | Not allowed, like any freed pointer |

- Each handle and each id is a struct of its own, so passing a run where a chunk is expected, or a
  rule where a kind is, does not compile.
- Closing the engine closes everything opened from it.
- Closing a handle stops the calls that are still using it and waits until they have ended. It then
  returns `FACTS_ERROR_CALLS_RUNNING`, whose `detail` names them, but the handle is closed all the
  same. The stopped calls return `FACTS_ERROR_INVALID_HANDLE`, and a stopped save changes nothing.
  A save that was already committing returns `FACTS_OK`.
- The getters of a `FactsData` fail once its engine is closed. It must still be freed, and pointers
  returned earlier stay valid until then.
- After closing, a `FactsBatch` can still be filled, but recording it into a change set is an error.
- The layout of objects is hidden, so it can change without breaking hosts.
- Recording results does not wait for the database. Cancelling never waits.
- A host function that calls back into the engine gets an error instead of a deadlock.
- Facts and keys passed into the engine go in a `FactsBatch`. Timestamps use `FactsTimestamp`, in
  100 ns ticks since 1970 UTC.

## Errors

The caller creates a `FactsError`, usually on the stack, and has nothing to free. Only a call that
fails sets it. It must not be `NULL`: such a call does nothing and returns
`FACTS_ERROR_INVALID_ARGUMENT`.

| Part of `FactsError` | Contents |
| --- | --- |
| `message` | What went wrong: a fixed text of the library |
| `data` | Numbers for programs. The returned code tells which member is set, if any |
| `detail` | What the message is about, such as a path. Cut off if it is too long |

The code consists of:

| Bits | Meaning |
| --- | --- |
| 16 to 23 | The category. `0xFF` is a bug in the engine |
| 0 to 15 | The exact error |

Once released, a code never changes its meaning. If the engine hits a bug, it returns such a code,
and the engine handle must be opened again. The database stays consistent.

C# turns codes into exceptions: `ArgumentException`, `ObjectDisposedException`,
`OperationCanceledException` and `InvalidOperationException` where they fit. Every other error has a
class of its own below `FactsException`, such as `SqliteTooOldException`. C# itself throws
`ValueDoesNotFitException` for a stored value that the property's type cannot hold, for example
after a `long` property became `int`. The data is not damaged. It throws `InvalidTextException`
for a text with an unpaired surrogate, which cannot be stored as UTF-8.

Malformed input is an error: a null pointer with a length, invalid UTF-8, an unknown number. So is a
result that does not fit the job: an unknown attempt, a second result, a kind the rule does not
output, a wrong type, a missing key. A pointer to freed memory, or a length beyond the end of a
buffer, cannot be detected.

## Opening from C#

```csharp
await using var engine = await facts.Open(new DatabaseOptions
{
    Path = "theses.db",
    Mode = DatabaseMode.OpenExisting,          // by default, a missing file is created
    BusyTimeout = TimeSpan.FromSeconds(5),     // how long to wait for locks, 30 seconds by default
}, handlers, ct);
```

`handlers` says what to do when [the declarations changed](17-changing-declarations.md) or [the
files are missing](09-files.md#where-the-files-are). In C there are no callbacks: ask
`facts_get_need` after opening, settle it, and ask again until nothing is needed.

`Vfs` names the SQLite VFS that reads and writes the file. An unknown name is an error.

`Open` also takes an ordinary `Microsoft.Data.Sqlite` connection string, and turns it into the same
options. The string may also be used for other connections, so the engine ignores `Cache`,
`Pooling`, `Foreign Keys` and `Recursive Triggers`. It always uses its own connection and cache and
checks foreign keys, and it has no triggers. These are errors: `Mode=ReadOnly`, `Mode=Memory` (use
`Data Source=:memory:`), and `Cache=Shared` with `:memory:`, since that database belongs to the
engine alone.

Databases with a password are not supported yet
([#93](https://github.com/AntonC9018/FactsLib/issues/93)). Until then, a password is an error. It
never appears in errors or logs.

## Disposing in C#

Await every call before you dispose what it was made on. Disposing an engine, a partition, a query
result or a change set stops the calls on it that still run, and then throws an
`InvalidOperationException`:

> `Save` was still running when the engine was disposed. Did you forget to await it?

- It is disposed anyway. A stopped save changes nothing, but one that was already committing
  succeeds. The task of the save tells which it was.
- A call that you cancelled also runs until it has stopped, so await it too.
- Cancelling or disposing also stops a call that waits for another program's lock on the database.
  But opening a database, `Migrate` and `StartRun` look at their token only before they start.
- If another exception is already leaving the `await using` block, this one replaces it.

## Generated code

A source generator writes the properties of accessors and the code that passes facts to the
engine. It needs C# 14.

- `[FactKind]` without a `[FactKey]` is a build error.
- The generated code is `internal` when the fact is `internal`.
- The generated code numbers the properties. The numbers are checked when the engine opens. After
  changing the order of properties, call `Migrate`.
- Other languages and tools can find a property by its name.

## Memory in C#

- `job.Inputs` and the results of queries do not copy the data. Each is an `Accessor<T>`: a
  reference to the C# object that owns the engine's memory, and the position of the value. Reading
  one value takes about 20 ns.
- `GetValue()` builds the whole plain object, which holds ordinary strings and arrays.
- Disposing a query result makes its accessors throw, and so does ending a chunk. Disposing the
  engine does it to all of them. What `GetValue()` returned keeps working.
- The memory of query results is freed some time after the result was disposed, once nothing refers
  to it. So an accessor can never read freed memory, even while another thread disposes the result.
- Dispose engines, partitions and query results. One that is never disposed is closed some time
  after nothing refers to it. Until then, an engine keeps its database file open.
- Accessors compare by content, so they work as keys of a dictionary.
- The lambda of a computed property is called through one native function. An exception in it
  becomes an error of the query.

### Text and bytes

A `string` property reads as `Accessor<string>`, and a `byte[]` property as `Accessor<byte[]>`.
Both are small structs that only say where the value is, like any other accessor:

```csharp
Accessor<string> path = job.Inputs.Pdf.Path;   // nothing is copied
Console.WriteLine($"Reading {path}");          // formats without copying
ReadOnlySpan<byte> utf8 = path.GetRawUtf8();   // the engine's own memory
string text = path.GetValue();                 // makes a string
```

For `Accessor<byte[]>`, `GetRawBytes()` gives the bytes in place and `GetValue()` makes a
`byte[]`.

- They can be optional, stored and used as keys of a dictionary, and throw once their chunk has
  ended, or their query result or the engine was disposed.
- The spans of `GetRawUtf8()` and `GetRawBytes()` are the one thing here that is not checked. Do not
  use them after that. The compiler already refuses to keep them across an `await`, in a field or in
  a lambda.
- For a query, use these spans inside the body of the `await foreach`. If you keep facts for later,
  take them again each time.
- A span does not keep its memory alive, so something else must still refer to the fact while you
  read it. Never return a span from a method that got the fact itself: return the accessor instead.

No C# method gives a `CancellationToken` a default value, so forgetting to pass one on does not
compile.
