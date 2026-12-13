{ rustPlatform, lib, stdenv, pkg-config, sqlite, coreutils, bash, e2fsprogs, openssh, nix, systemd }:
rustPlatform.buildRustPackage {
  pname = "workspace-vm";
  version = "0.2.0";
  src = ./.;
  cargoLock.lockFile = ./Cargo.lock;
  nativeBuildInputs = [ pkg-config sqlite rustPlatform.bindgenHook ];
  # Check query macros against the shipped migrations, not a live workspace DB.
  preBuild = ''
    schema="$TMPDIR/workspace-build-schema.sqlite3"
    for migration in migrations/*.sql; do
      sqlite3 -bail "$schema" < "$migration"
    done
    export DATABASE_URL="sqlite:$schema"
  '';
  buildInputs = [ sqlite ];
  env = {
    LIBSQLITE3_SYS_USE_PKG_CONFIG = "1";
    WORKSPACE_VM_PATH = lib.makeBinPath ([ coreutils bash openssh e2fsprogs nix ] ++ lib.optional stdenv.hostPlatform.isLinux systemd)
      + lib.optionalString stdenv.hostPlatform.isDarwin ":/usr/bin:/bin:/usr/sbin:/sbin";
  };
}
