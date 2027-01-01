{ lib, rustPlatform, buildNpmPackage, importNpmLock, cmake, pkg-config, perl }:

let
  inherit (lib) fileset;
  version = (lib.importTOML ../Cargo.toml).workspace.package.version;

  web = buildNpmPackage {
    pname = "cfbartifacts-web";
    inherit version;
    src = ../web;
    npmDeps = importNpmLock { npmRoot = ../web; };
    npmConfigHook = importNpmLock.npmConfigHook;
    installPhase = "cp -r dist $out";
  };
in
rustPlatform.buildRustPackage {
  pname = "cfbartifacts";
  inherit version;
  src = fileset.toSource {
    root = ../.;
    fileset = fileset.unions [ ../Cargo.toml ../Cargo.lock ../build.rs ../src ../cli ../common ../config.example.toml ];
  };
  cargoBuildFlags = [ "--workspace" ];
  cargoLock.lockFile = ../Cargo.lock;
  nativeBuildInputs = [ cmake pkg-config perl ];
  # The hook for Cargo asks for the SQLite of nixpkgs. All other builds have the bundled one.
  preBuild = ''
    export LIBSQLITE3_SYS_USE_PKG_CONFIG=0
    mkdir -p web && cp -r ${web} web/dist
  '';
  # The CI runs the tests.
  doCheck = false;

  meta = {
    description = "Project archive with MCP and a CLI";
    homepage = "https://github.com/cofob/cfbartifacts";
    mainProgram = "cfbartifacts";
  };
}
