# FactsLib

An embeddable incremental computation engine: it records facts and their dependencies, and works out
what to recompute after a change.

**In development.** So far the package only loads the engine into SQLite. The
[guide](https://github.com/AntonC9018/FactsLib/blob/main/docs/guide/README.md) describes what v1
will do.

## Requirements

- .NET 10 or later
- x64 Windows, or x64 Linux with glibc 2.28 or later
- SQLite 3.55.0 or later, which is newer than the one in Microsoft.Data.Sqlite. Reference it too:

```xml
<PackageReference Include="SQLite" Version="3.55.0" />
```

```csharp
using FactsLib;

Console.WriteLine(FactsSqlite.GetVersion());
```
