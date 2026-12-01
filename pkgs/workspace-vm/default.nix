{ callPackage, lib, writeShellScriptBin, runner, storeDisk, contract
, launcherName ? "workspace-vm", sessionAlias ? null }:
let tool = callPackage ./tool.nix {}; in
writeShellScriptBin launcherName ''
  ${lib.optionalString (sessionAlias != null) ''
    # Translate only the subcommand, never an option value or a guest argument.
    prefix=()
    while (( $# )); do
      case "$1" in
        --state-dir) (( $# >= 2 )) || break; prefix+=("$1" "$2"); shift 2 ;;
        --state-dir=*) prefix+=("$1"); shift ;;
        ${lib.escapeShellArg sessionAlias}) shift; set -- session "$@"; break ;;
        *) break ;;
      esac
    done
    set -- "''${prefix[@]}" "$@"
  ''}
  exec ${tool}/bin/workspace-vm --contract ${contract} --runner ${runner} --store ${storeDisk} "$@"
''
