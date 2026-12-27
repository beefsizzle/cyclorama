{
  description = "Color-cycling wallpapers for Wayland";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  };

  outputs =
    { self, nixpkgs }:
    let
      lib = nixpkgs.lib;

      forEachSystem =
        f:
        lib.genAttrs [
          "x86_64-linux"
          "aarch64-linux"
        ] (system: f system nixpkgs.legacyPackages.${system});
    in
    {
      packages = forEachSystem (
        _system: pkgs: {
          default = pkgs.rustPlatform.buildRustPackage {
            pname = "cyclorama";
            version = (lib.importTOML ./Cargo.toml).package.version;

            # only what the build reads, so a change to the README doesn't build it again
            src = lib.fileset.toSource {
              root = ./.;
              fileset = lib.fileset.unions [
                ./Cargo.toml
                ./Cargo.lock
                ./src
                ./prompts
                ./examples
              ];
            };

            cargoLock.lockFile = ./Cargo.lock;

            # the list copies pictures and prompts with wl-copy. a full path instead of a wrapper keeps
            # the process named cyclorama, for `pkill -USR1 cyclorama`
            postPatch = ''
              substituteInPlace src/tui/chatbot.rs \
                --replace-fail 'Command::new("wl-copy")' 'Command::new("${lib.getExe' pkgs.wl-clipboard "wl-copy"}")'
            '';

            meta = {
              description = "Color-cycling wallpapers for Wayland";
              homepage = "https://github.com/beefsizzle/cyclorama";
              license = lib.licenses.mit;
              platforms = lib.platforms.linux;
              mainProgram = "cyclorama";
            };
          };
        }
      );

      # building the package runs the tests too
      checks = forEachSystem (system: _pkgs: { default = self.packages.${system}.default; });

      devShells = forEachSystem (
        system: pkgs: {
          default = pkgs.mkShell {
            inputsFrom = [ self.packages.${system}.default ];

            packages = with pkgs; [
              rustfmt
              clippy
              rust-analyzer
              wl-clipboard
            ];
          };
        }
      );
    };
}
