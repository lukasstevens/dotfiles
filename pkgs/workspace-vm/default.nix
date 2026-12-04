{ callPackage, lib, writeShellScriptBin, runner, storeDisk, contract
, launcherName ? "workspace-vm", sessionAlias ? null, defaultAction ? null }:
let tool = callPackage ./tool.nix {}; in
writeShellScriptBin launcherName ''
  # Translate only the subcommand, never an option value or a guest argument.
  prefix=()
  while (( $# )); do
    case "$1" in
      --state-dir|--cpus|--memory) (( $# >= 2 )) || break; prefix+=("$1" "$2"); shift 2 ;;
      --state-dir=*|--cpus=*|--memory=*) prefix+=("$1"); shift ;;
      ${lib.optionalString (sessionAlias != null) ''
        ${lib.escapeShellArg sessionAlias}) shift; set -- session "$@"; break ;;
      ''}
      *) break ;;
    esac
  done
  ${lib.optionalString (defaultAction != null) ''
    (( $# )) || set -- ${lib.escapeShellArg defaultAction}
  ''}
  set -- "''${prefix[@]}" "$@"
  exec ${tool}/bin/workspace-vm --contract ${contract} --runner ${runner} --store ${storeDisk} "$@"
''
