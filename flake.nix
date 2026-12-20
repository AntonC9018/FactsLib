{
  description = "Dev shell of FactsLib";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";

  outputs =
    { nixpkgs, ... }:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
    in
    {
      devShells.${system}.default = pkgs.mkShell {
        RUST_LIB_SRC = pkgs.rustPlatform.rustLibSrc;
        packages = [
          pkgs.cargo
          pkgs.clippy
          pkgs.llvmPackages.clang-unwrapped
          pkgs.rustc
          pkgs.rustfmt
          pkgs.rust-cbindgen
          pkgs.cargo-nextest
          pkgs.cargo-about
          pkgs.cargo-deny
          pkgs.dotnetCorePackages.sdk_10_0
          pkgs.actionlint
          pkgs.python3
        ];
      };
    };
}
