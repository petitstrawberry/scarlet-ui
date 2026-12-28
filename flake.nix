{
  description = "Scarlet UI";

  nixConfig = {
    extra-substituters = [ "https://scarlet-rust-toolchain.cachix.org" ];
    extra-trusted-public-keys = [
      "scarlet-rust-toolchain.cachix.org-1:p+coBExi0nNTIvWF/oM9H9/1/GhwFtqGZ2Vs+4pYl6o="
    ];
  };

  inputs = {
    # The Scarlet toolchain and its Cargo builder.
    scarlet-rust-toolchain.url = "github:petitstrawberry/scarlet-rust-nix/2e7661dd631ff2bad8226f58624d3c85b698569a";
    # The toolchain's own package set, so its cached builds are reused.
    nixpkgs.follows = "scarlet-rust-toolchain/nixpkgs";
  };

  outputs =
    { nixpkgs, scarlet-rust-toolchain, ... }:
    let
      lib = nixpkgs.lib;
      supportedSystems = [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
      ];
      forAllSystems = f: lib.genAttrs supportedSystems (system: f system);
      triples = {
        aarch64 = "aarch64-unknown-scarlet";
        riscv64 = "riscv64gc-unknown-scarlet";
      };

      mkShell = system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
          rustToolchain = scarlet-rust-toolchain.packages.${system}.scarlet-rust-toolchain;

          rustHostTriple = {
            x86_64-linux = "x86_64-unknown-linux-gnu";
            aarch64-linux = "aarch64-unknown-linux-gnu";
            x86_64-darwin = "x86_64-apple-darwin";
            aarch64-darwin = "aarch64-apple-darwin";
          }.${system};

          rustBootstrapConfig = pkgs.writeText "scarlet-rust-bootstrap.toml" ''
            change-id = "ignore"

            [build]
            patch-binaries-for-nix = true

            [llvm]
            download-ci-llvm = false
          '';
        in
        pkgs.mkShell {
          packages = [
            rustToolchain
          ] ++ pkgs.lib.optionals pkgs.stdenv.isLinux [
            # Font rendering for native desktop preview (winit + softbuffer)
            pkgs.fontconfig
            pkgs.dejavu_fonts
          ];

          CARGO_NET_GIT_FETCH_WITH_CLI = "true";
          RUST_BOOTSTRAP_CONFIG = "${rustBootstrapConfig}";
          SCARLET_RUST_HOST_TRIPLE = rustHostTriple;
          LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath [
            pkgs.stdenv.cc.cc.lib
          ];

          shellHook = ''
            export PATH="${rustToolchain}/bin:$PATH"
          '';
        };
    in
    {
      devShells = forAllSystems (system: {
        default = mkShell system;
      });

      # Scarlet artifacts, for Scarlet images to compose:
      #
      #   scarlet-<arch>-window          the window chrome C ABI for natively
      #                                  rendered content, lib/libscarlet_ui_window.so
      #   scarlet-<arch>-widget-factory  the widget gallery,
      #                                  bin/scarlet-ui-widget-factory
      #   scarlet-<arch>-orbit           the 3D solar system demo,
      #                                  bin/scarlet-ui-orbit
      packages = forAllSystems (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
          src = lib.fileset.toSource {
            root = ./.;
            fileset = lib.fileset.unions [
              ./Cargo.toml
              ./Cargo.lock
              ./LICENSE
              ./crates
              ./examples
              ./tools
            ];
          };
          # One set of offline sources for the workspace lock.
          cargoDeps = scarlet-rust-toolchain.lib.vendorCargoDeps {
            inherit pkgs;
            name = "scarlet-ui";
            lockFile = "${src}/Cargo.lock";
            hash = "sha256-6jbACqVFtEiKdlqXpj3s9OwJbVWlcKCQlx5PnGfMOzc=";
          };
          build =
            arch: args:
            scarlet-rust-toolchain.lib.buildRustPackage (
              {
                inherit pkgs src cargoDeps;
                target = triples.${arch};
                postInstall = ''
                  install -Dm644 ${src}/LICENSE $out/share/licenses/scarlet-ui/LICENSE
                '';
              }
              // args
            );

          window =
            arch:
            build arch {
              name = "scarlet-ui-scarlet-${arch}-window";
              package = "scarlet-ui-window-c";
              libraries = [ "scarlet_ui_window" ];
            };

          widgetFactory =
            arch:
            build arch {
              name = "scarlet-ui-scarlet-${arch}-widget-factory";
              package = "scarlet-ui-widget-factory";
              bins = [ "scarlet-ui-widget-factory" ];
            };

          orbit =
            arch:
            build arch {
              name = "scarlet-ui-scarlet-${arch}-orbit";
              package = "scarlet-ui-orbit";
              bins = [ "scarlet-ui-orbit" ];
            };
        in
        {
          scarlet-aarch64-window = window "aarch64";
          scarlet-aarch64-widget-factory = widgetFactory "aarch64";
          scarlet-aarch64-orbit = orbit "aarch64";
          scarlet-riscv64-window = window "riscv64";
          scarlet-riscv64-widget-factory = widgetFactory "riscv64";
          scarlet-riscv64-orbit = orbit "riscv64";
        }
      );
    };
}
