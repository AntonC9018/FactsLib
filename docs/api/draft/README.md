# Interface draft for #71

The public interface proposed for "Facts in and out", for review before it is implemented.
Bodies are stubs. It goes away when the real code lands.

- `lib/`: the C# library (`Lib.cs`) and hidden plumbing for generated code (`Shape.cs`).
- `cs/`: what the generator writes (`Generated.cs`) and examples (`Use.cs`), in a separate
  project so they see only the public interface. `dotnet build` in `cs/` checks them.
- `bad/` and `cases.txt`: misuse that must not compile.
- `analyzer-cases.txt`: misuse that compiles in C# and that the generator's analyzer must refuse.
- `rs/`: the Rust core. `cargo check` in `rs/` checks it.
- `facts.h`: the C interface.
