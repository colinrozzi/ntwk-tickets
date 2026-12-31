{
  description = "ntwk-tickets: tickets on ntwk";

  inputs = {
    # Its packages: the wasms the core is composed with and ntwk-host embeds. The same revision as
    # ntwk-host and ntwk-syncer in Cargo.lock: tools/update-deps.sh moves both
    ntwk.url = "github:colinrozzi/ntwk";

    # the same Rust as ntwk's
    nixpkgs.follows = "ntwk/nixpkgs";
  };

  outputs = { nixpkgs, ntwk, ... }:
    let
      inherit (nixpkgs) lib;
      eachSystem = f: lib.genAttrs (lib.attrNames ntwk.packages) (system:
        f nixpkgs.legacyPackages.${system} ntwk.packages.${system});

      # What's wrong if Cargo.lock and flake.lock have different ntwks, or ""
      mismatch =
        let
          source = (lib.findFirst (p: p.name == "ntwk-host") { } (lib.importTOML ./Cargo.lock).package).source or "";
          crates = lib.last (lib.splitString "#" source);
          wasms = ntwk.rev or "a local checkout";
        in
        lib.optionalString (crates != wasms) ''
          two different ntwks: tools/update-deps.sh takes the newest for both
            Cargo.lock (ntwk-host, ntwk-syncer): ${if source == "" then "a local checkout (tools/local-deps.sh is on: use ./build.sh)" else crates}
            flake.lock (its wasms): ${wasms}'';

      vendored = lockFile: { inherit lockFile; allowBuiltinFetchGit = true; };
    in
    {
      packages = eachSystem (pkgs: ntwkPkgs:
        let
          # One of the actors, built as build.sh does. The core's manifest is for the root,
          # which has it built in
          wasm = dir: pkgs.stdenv.mkDerivation {
            name = "ntwk-tickets-${dir}";
            src = lib.fileset.toSource {
              root = ./.;
              fileset = lib.fileset.unions [ (./. + "/${dir}") ./core/manifest.toml ];
            };
            sourceRoot = "source/${dir}";
            cargoDeps = pkgs.rustPlatform.importCargoLock (vendored (./. + "/${dir}/Cargo.lock"));
            nativeBuildInputs = with pkgs; [ cargo rustc lld rustPlatform.cargoSetupHook ];
            buildPhase = ''
              runHook preBuild
              cargo build --release --offline --locked --target wasm32-unknown-unknown --target-dir target
              runHook postBuild
            '';
            installPhase = ''
              runHook preInstall
              install -Dm644 -t $out target/wasm32-unknown-unknown/release/*.wasm
              runHook postInstall
            '';
            # the wasm as cargo made it
            dontFixup = true;
          };
          wasms = ntwkPkgs.default;
        in
        rec {
          # The app without its host, for another to run it (a keeper): its root, tickets-app.wasm; the
          # packages that spawns, each by its file's name; and the manifest its node runs with, which
          # its setup takes. No binary, so no check that Cargo.lock has the same ntwk
          app = pkgs.runCommand "ntwk-tickets-app" { nativeBuildInputs = [ ntwkPkgs.ntwk-compose ]; } ''
            mkdir $out
            cp ${wasm "app"}/tickets_app.wasm $out/tickets-app.wasm
            cp ${wasms}/ntwk-node.wasm $out/
            cp ${ntwk}/node/manifest.toml $out/ntwk-node.toml
            ntwk-compose -o $out/tickets-core.wasm ${wasm "core"}/tickets_core.wasm \
              ${wasm "rules"}/tickets_rules.wasm ${wasms}/ntwk-sync.wasm ${wasms}/ntwk-peers.wasm ${wasms}/ntwk-causal.wasm ${wasms}/ntwk-client.wasm \
              ${wasms}/ntwk-accepting.wasm
          '';

          default =
            if mismatch != "" then throw mismatch else
            pkgs.rustPlatform.buildRustPackage {
              pname = "ntwk-tickets";
              version = (lib.importTOML ./Cargo.toml).package.version;
              src = lib.fileset.toSource {
                root = ./.;
                fileset = lib.fileset.unions [ ./Cargo.toml ./Cargo.lock ./src ];
              };
              cargoLock = vendored ./Cargo.lock;
              nativeBuildInputs = [ pkgs.pkg-config ];
              # nixpkgs has aws-lc-sys and zstd-sys use the system's
              buildInputs = [ pkgs.aws-lc pkgs.zstd ];
              # ntwk-host and ntwk-syncer embed the node and the syncer from here
              NTWK_WASMS = "${wasms}";
              # where src/runtime.rs embeds the actors from
              preBuild = ''
                out_dir=target/wasm32-unknown-unknown/release
                install -Dm644 ${app}/tickets-app.wasm app/$out_dir/tickets_app.wasm
                install -Dm644 -t build ${app}/tickets-core.wasm
              '';
              # the tests talk over loopback
              doCheck = false;
              meta.mainProgram = "ntwk-tickets";
            };
        });

      # What build.sh and the tests need
      devShells = eachSystem (pkgs: ntwkPkgs: {
        default = pkgs.mkShell {
          packages = [ ntwkPkgs.ntwk-compose ] ++ (with pkgs; [ cargo rustc clippy rustfmt lld pkg-config ]);
          buildInputs = [ pkgs.openssl ] ++ lib.optional pkgs.stdenv.hostPlatform.isDarwin pkgs.libiconv;
          # build.sh stops on this
          NTWK_MISMATCH = mismatch;
          shellHook = ''
            export NTWK_WASMS="''${NTWK_LOCAL_WASMS:-${ntwkPkgs.default}}"
          '';
        };
      });
    };
}
