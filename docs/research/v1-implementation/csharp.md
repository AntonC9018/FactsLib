# FactsLib C# research, 2026-12-19

Legend: **[ran]** I ran it. **[read]** I only read the source. Spike code is in
[csharp-spike](csharp-spike)
(`Lib` fake engine API, `Gen` incremental generator, `App` guide code plus fake data, `Neg` failing
cases).

Versions today [ran, nuget/dotnet index]: .NET 11.0.1 GA (STS, supported to 2028-11-14), xunit.v3
4.0.4, Microsoft.CodeAnalysis.CSharp 5.13.0, Microsoft.Data.Sqlite 11.0.1. The dev SDK
11.0.100-rc.1 is a release candidate. thesis_automation uses `net11.0`, `LangVersion preview`,
`TreatWarningsAsErrors`, `Nullable enable`, and has xunit.v3 cached.

## 1. Spike: do the guide's C# lines compile?

Built: `[Fact]` records, nested key structs, generated C# 14 extension properties
(`extension(Accessor<Page> a) { public Accessor<PageKey> Key => ... }`), `FactCollection<T>`,
`job.Inputs.Page`, the rule declarations of chapters 3, 6, 7, the classify and attribute jobs,
`ExecuteAll`/`pass.Run` with method groups. The attribute job ran on a fake store:
`1->Ion, 2->Ion, 4->Ana`. All compiles under `LangVersion` 14 and `preview` with warnings as
errors. Extension blocks
([C# 14](https://learn.microsoft.com/en-us/dotnet/csharp/whats-new/csharp-14)) work on closed
generic receivers. No `partial` types are needed. [ran]

### What works as written [ran]

- `Anchor(i => i.Pdf)`, `.Where((i, p) => p.Key.Pdf == i.Pdf.Path)`,
  `.DependsOn(c => new { c.Type, c.Name })`, `Match(i => i.Pages)`, `PickGreatest(s => s.SubmittedAt)`.
  The library printed the trees, e.g. `(i, p) => (p.Key.Pdf == i.Pdf.Path)`, and compiled the Where
  tree to evaluate it against plain records.
- `async (job, ct) =>` shadowing `ct` compiles. `name is { } name` works if `Accessor<T>` is a
  struct and `string?` maps to `Accessor<string>?`. Accessors work as dictionary keys.
- Output kinds `T` (fact attribute), `T[]`, struct `T?` and a record of outputs are told apart by
  reflection. Inside a record of outputs, `Classification?` is readable per property.

### Which lambdas must be expression trees

All that name a property: `Anchor`, `Lookup`, `LookupSet`, `Match`, `Where`, `DependsOn`,
`PickGreatest`. Job code (`SortedBy`, the `Parallel.ForEachAsync` body) stays a delegate. The
syntax shown is accepted. Rejected in trees [ran, `Neg`]: `i.Pdf?.Path` (CS8072), tuple
`(p.Key, p.Image)` (CS8143; the guide's anonymous type is right), `is { Number: 1 }` (CS8122),
statement bodies (CS0834). Method calls such as `StartsWith` compile, so the engine must reject
them at declaration; chapter 6 should list the allowed forms.

### Can `T?` be told apart at run time?

- Property types: yes. `NullabilityInfoContext` gave `Nullable` for `Supervisor?`, `NotNull` for
  `Submission`, `Unknown` in a `#nullable disable` file (so "no nullable context" is detectable, as
  chapter 6 needs). A struct `Tag?` is `Nullable<Tag>`.
  [Docs](https://learn.microsoft.com/en-us/dotnet/api/system.reflection.nullabilityinfocontext)
  [read].
- Generic type arguments: **no**. `typeof(Rule<I, Package?>) == typeof(Rule<I, Package>)` is true,
  and `facts.Rule<TagInputs, Package?>(...)` is the same call as with `Package`. The rule of
  chapter 3's output table cannot see `Classification?`. A struct `Tag?` works.

### Lines that fail as written, with the smallest fix

| # | Guide | Problem | Fix |
| --- | --- | --- | --- |
| 1 | ch 2 `[Fact]` | `CS0104: 'Fact' is ambiguous between FactsLib.FactAttribute and Xunit.FactAttribute` in any file with `using Xunit;` (xunit.v3 adds it) [ran] | Rename to `[FactKind]` (matches `facts.Kind<T>()`) |
| 2 | ch 3 output table, `Rule<ClassifyInputs, Classification?>` | Optional class output undetectable (above) | Second factory `facts.OptionalRule<I, O>(...)` returning `Rule<I, O?>`. Mixing them gives nullable warning CS8619 |
| 3 | ch 6 `Lookup(i => i.Supervisor)` then `s.Name` | With `Func<TIn,TFact>`, `TFact` infers as `Supervisor?` and `s` is nullable: CS8602, an error under thesis_automation's `TreatWarningsAsErrors` [ran] | `Lookup<TFact>(Expression<Func<TIn, TFact?>>)` unconstrained, plus an overload `where TFact : struct` with the same parameter (for `Tag?`). A class and a struct overload cannot coexist (CS0111) |
| 4 | ch 3/4, `ClassifyInputs(Page Page)` and `job.Inputs.Page` | `job.Inputs` is not the record: `.Page` is `Accessor<Page>`, `Pages` yields accessors | Say so. `Job.Inputs` is `Inputs<TIn>`; the generator writes `extension(Inputs<ClassifyInputs> i)`. It finds `TIn` from `facts.Rule<TIn,...>` call sites, so it sees only calls in the same project |
| 5 | ch 2 `record struct Year(int Value)` | A generated extension `Value` on `Accessor<Year>` is silently shadowed by `Accessor<T>.Value` (instance wins) [ran] | Ch 20's build error must cover every type the generator maps, not only facts. Also reject `ToString`, `Equals`, `GetHashCode`, `GetType` |
| 6 | ch 3 `SplitOutputs(PdfInfo Info, ...)`, `job.Complete(new SplitOutputs(info, pages))` | `PdfInfo`, `info`, `pages` do not exist | Add `[Fact] record PdfInfo([FactKey] string Path, int Pages);` |
| 7 | all `[Fact] record X` | Types are `internal`. A `public` generated class gives CS0053/CS0055 [ran] | Generator emits the lowest accessibility of the types involved |
| 8 | ch 6 `DateTime SubmittedAt` | Ch 2 says timestamps are UTC instants; `DateTime` has a `Kind` | Use `DateTimeOffset` or state `DateTime` must be UTC (not a compile failure) |

Untested (host side): `year.Record/Retract/Rescan/InputFile`, `Fingerprint<T>`, `Hash<T>`.

### Generator notes

- Use `ForAttributeWithMetadataName` and equatable record models. My spike keeps `ISymbol` in the
  pipeline, which the
  [cookbook](https://github.com/dotnet/roslyn/blob/main/docs/features/incremental-generators.cookbook.md)
  warns against [read]. Target `netstandard2.0`, pack under `analyzers/dotnet/cs` [read]; Roslyn
  5.0.0 built mine [ran].
- Interceptors would fix item 2 but are experimental per the cookbook.
- Consumers need SDK 10+ for C# 14.

## 2. Build loop

Real projects [read]:

- Temporal .NET SDK (Rust core):
  [Temporalio.csproj](https://github.com/temporalio/sdk-dotnet/blob/main/src/Temporalio/Temporalio.csproj)
  runs `cargo build --locked` in a target before `DispatchToInnerBuilds;PreBuildEvent` and copies
  the library to the output root. Setting `BridgeLibraryRoot` skips cargo and packs prebuilt
  libraries into `runtimes/{rid}/native/`. CI
  ([nuget-package.yml](https://github.com/temporalio/sdk-dotnet/blob/main/.github/workflows/nuget-package.yml))
  builds each native on its OS, uploads artifacts, packs once.
- Cysharp
  [YetAnotherHttpHandler.csproj](https://github.com/Cysharp/YetAnotherHttpHandler/blob/main/src/YetAnotherHttpHandler/YetAnotherHttpHandler.csproj):
  no `Exec`; cargo runs outside, the csproj maps outputs to `runtimes/{rid}/native/`.
- Bitwarden
  [RustSdk.csproj](https://github.com/bitwarden/server/blob/main/util/RustSdk/RustSdk.csproj):
  `cargo build --release` in a `PreBuild` target.

My test [ran]: a `runtimes/linux-x64/native/libmini.so` copy in a plain project did **not** load
(no deps.json entry); a copy to the output root did. So the in-repo loop copies to the root, as
Temporal does. The `runtimes/{rid}/native/` layout is for packages
([docs](https://learn.microsoft.com/en-us/nuget/create-packages/native-files-in-net-packages) [read]).

**Recommendation:** the Temporal pattern: one MSBuild target in the package csproj, with an
override property for CI.

```xml
<PropertyGroup>
  <FactsLib>libfacts.so</FactsLib>   <!-- facts.dll on Windows -->
</PropertyGroup>
<Target Name="CargoBuild" BeforeTargets="DispatchToInnerBuilds;PreBuildEvent"
        Condition="'$(FactsNativeRoot)' == ''">
  <Exec Command="cargo build --locked $(CargoProfileArg)" WorkingDirectory="$(MSBuildThisFileDirectory)../../engine"
        EnvironmentVariables="CARGO_BUILD_JOBS=4" />
  <ItemGroup>
    <Content Include="$(MSBuildThisFileDirectory)../../engine/target/$(CargoProfile)/$(FactsLib)"
             CopyToOutputDirectory="PreserveNewest" Link="$(FactsLib)" />
  </ItemGroup>
</Target>
<Target Name="PackNatives" BeforeTargets="DispatchToInnerBuilds" Condition="'$(FactsNativeRoot)' != ''">
  <ItemGroup>
    <Content Include="$(FactsNativeRoot)/linux-x64/libfacts.so" Pack="true" PackagePath="runtimes/linux-x64/native/" />
    <Content Include="$(FactsNativeRoot)/win-x64/facts.dll" Pack="true" PackagePath="runtimes/win-x64/native/" />
  </ItemGroup>
</Target>
```

A no-change `cargo build` of a tiny crate took 0.2 s [ran], so no `Inputs/Outputs` is needed. Keep
the generator project free of cargo. Cargo and a C compiler (bundled SQLite) must be on PATH; on
NixOS put them in the dev shell, and add an error that names `cargo` when missing. The `Content`
copy must also read `FactsNativeRoot` when set, so CI's `dotnet test` finds the prebuilt file.

## 3. Consuming before a release

**Recommendation: a local NuGet feed**, one prerelease version per pack (`0.1.0-dev.N`). `dotnet
pack` writes to a folder; thesis_automation lists it in `nuget.config`. Reasons:

- The package is the only way the consumer sees the real shape: generator under `analyzers/`,
  natives under `runtimes/`. A `ProjectReference` skips that, needs the generator wired as
  `OutputItemType="Analyzer"`, and forces cargo into thesis_automation's build and CI.
- GitHub Packages needs a classic PAT with `read:packages` even for public packages, and feeds are
  per owner
  ([docs](https://docs.github.com/en/packages/working-with-a-github-packages-registry/working-with-the-nuget-registry)
  [read]). Worth it once a second machine consumes the package.
- Bump the version per pack or the NuGet cache serves the old one. Folder feeds are a standard
  `nuget.config` source (page not fetched).

## 4. CI: smallest matrix

Two jobs. `natives` (matrix linux, windows) builds the library, runs `dotnet test`, uploads the
file. `pack` (one runner) downloads both and packs once.

```yaml
name: ci
on: [push, pull_request]
jobs:
  natives:
    strategy:
      fail-fast: false
      matrix:
        include:
          - { os: ubuntu-24.04, rid: linux-x64, file: libfacts.so }
          - { os: windows-2025, rid: win-x64,   file: facts.dll }
    runs-on: ${{ matrix.os }}
    steps:
      - uses: actions/checkout@v7
      - uses: actions/setup-dotnet@v6
        with: { dotnet-version: 11.0.x }
      - name: Rust (Windows)
        if: runner.os == 'Windows'
        run: cargo build --release --locked
        working-directory: engine
      - name: Rust (Linux, glibc 2.28 baseline)
        if: runner.os == 'Linux'
        run: |
          docker run --rm -v "$PWD:/w" -w /w/engine quay.io/pypa/manylinux_2_28_x86_64 sh -c \
            'curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal \
             && . $HOME/.cargo/env && cargo build --release --locked'
          sudo chown -R "$USER" engine/target
      - run: dotnet test -c Release -p:FactsNativeRoot=$PWD/engine/target/release -m:4
      - uses: actions/upload-artifact@v7
        with: { name: "${{ matrix.rid }}", path: "engine/target/release/${{ matrix.file }}" }
  pack:
    needs: natives
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/checkout@v7
      - uses: actions/setup-dotnet@v6
        with: { dotnet-version: 11.0.x }
      - uses: actions/download-artifact@v8
        with: { path: natives }
      - run: dotnet pack -c Release -p:FactsNativeRoot=$PWD/natives -p:ContinuousIntegrationBuild=true
      - uses: actions/upload-artifact@v7
        with: { name: nupkg, path: "**/bin/Release/*.nupkg" }
```

The YAML is not run (no runner here). Latest action tags: checkout v7.0.1, setup-dotnet v6.1.0,
upload-artifact v7.0.2, download-artifact v8.0.2 [ran, `gh api`]. The two GitHub pages I fetched
disagree on what `ubuntu-latest` is (24.04 vs 26.04:
[runners](https://docs.github.com/en/actions/reference/runners/github-hosted-runners),
[runner-images](https://github.com/actions/runner-images)), so pin labels, and use a container for
glibc.

### glibc and NixOS

- A std-using cdylib built here references up to `GLIBC_2.34` [ran, `objdump -T`], so a binary
  built on a current distro will not load on Debian 11 or Ubuntu 20.04. Build in an old-glibc
  container: Temporal uses `manylinux2014` (glibc 2.17); `manylinux_2_28` (AlmaLinux 8) is
  supported ([pypa/manylinux](https://github.com/pypa/manylinux) [read]; glibc numbers come from the
  image names). The bundled SQLite compile (C compiler) happens there too. Check with
  `objdump -T libfacts.so | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -1` as a CI step, failing
  above 2.28.
- NixOS-built binary: the `.so` has `RUNPATH` into `/nix/store/...-glibc-2.42` and `NEEDED
  ld-linux-x86-64.so.2` [ran, `readelf`]. In an ordinary dotnet on NixOS it **loaded and ran**
  (`mini_add(40,2)` returned 42; dotnet's own glibc 2.44 was the one loaded) [ran]. Elsewhere the
  missing store path in `RUNPATH` is ignored and the system glibc is used, which works only if
  that glibc has the needed symbol versions (above) [read: standard ld.so behaviour; not run on
  another distro].

## 5. Debugging across the boundary

- Visual Studio (Windows): tick "Enable native code debugging", then F11 steps from C# into native
  code ([tutorial](https://learn.microsoft.com/en-us/visualstudio/debugger/how-to-debug-managed-and-native-code),
  [read], C++ example; a Rust MSVC cdylib has a `.pdb`, untested).
- Rider: mixed-mode (.NET + C/C++) is **Windows only**, Rust not mentioned
  ([docs](https://www.jetbrains.com/help/rider/Mixed_mode_debugging.html) [read]).
- VS Code / Linux: no step-into. Run the test, attach CodeLLDB to the process
  (`"type": "lldb", "request": "attach", "pid": "${command:pickProcess}"`,
  `sourceLanguages: ["rust"]`; may need ptrace relaxed;
  [manual](https://github.com/vadimcn/codelldb/blob/master/MANUAL.md) [read]). Only one tracer per
  process on Linux (not sourced), so pause C# before the call, then attach. Untested.

So stepping will be slow for a C# developer. The library should make it rare:

- A log callback `facts_set_log(level, callback)` into `ILogger`, one category per component, with
  a `FACTS_LOG` override. Rust side: the `tracing` crate
  ([docs](https://docs.rs/tracing/latest/tracing/), not fetched).
- Errors carry a code, message and Rust source location. A panic is caught at the ABI boundary and
  returned as a bug code (ch 20) with a backtrace
  ([std::backtrace](https://doc.rust-lang.org/std/backtrace/index.html), not fetched); never unwind
  into C#.
- Make "why" data: ch 4's attempts and ch 5's observations, plus an `Explain(job)` call returning
  what changed. Log scopes carry the attempt id. A switch traces every ABI call, to reproduce a
  failure without the host.

## 6. Keeping the guide and the code from drifting

- Extract from Markdown: a runner compiles fenced `csharp` blocks, wrapped like
  [rustdoc](https://doc.rust-lang.org/rustdoc/write-documentation/documentation-tests.html) wraps
  in `fn main` [read]. The guide's fragments (`year.Record(...)`, `job.Complete(new
  SplitOutputs(info, pages))`, `Ocr`) have no context, so each needs hidden setup lines, and
  nothing runs them against data. I would write the extractor myself (Roslyn, 100-300 lines).
- Include from compiled code: examples live in a test project; the Markdown holds `snippet: Name`
  and [MarkdownSnippets](https://github.com/SimonCropp/MarkdownSnippets) inserts the block
  (`// begin-snippet: Name` markers, dotnet tool needing .NET 10+, MSBuild task, GitHub Action)
  [read, not run].

**Recommendation: include from compiled code**, as xunit.v3 tests. Each test holds one example with
the shown part between markers and assertions after it, run against the fake data source. That
catches wrong behaviour too. CI runs the tool and `git diff --exit-code`. The website is VitePress
(`website/package.json`); inserted blocks are plain fences. I did not check MarkdownSnippets'
failure options for a missing snippet; confirm before relying on it. 


## Not confirmed

MarkdownSnippets CI behaviour; stepping into a Rust cdylib in VS/Rider; the Windows CI legs;
interceptor status; the real engine's glibc floor; the `ptrace` claim; Rust pinning on runners (use
`rust-toolchain.toml`).
