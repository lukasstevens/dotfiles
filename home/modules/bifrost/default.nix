{ config, lib, pkgs, bifrostPkgs, ... }:
let
  cfg = config.services.bifrost;
  packages = bifrostPkgs.legacyPackages.${pkgs.stdenv.hostPlatform.system};
  endpoint = import ./endpoint.nix;
  inherit (endpoint) loopback gatewayPort adapterPort;
  # Everything the subscription adapter offers; Pi discovers the list.
  all = [ "*" ];
  virtualKey = "${endpoint.virtualKeyDir}/${endpoint.virtualKeyFile}";
  dir = "${config.home.homeDirectory}/${endpoint.stateDir}";
  sqlite = name: { enabled = true; type = "sqlite"; config.path = "${dir}/${name}.db"; };
  gatewayConfig = pkgs.writeText "bifrost-config.json" (builtins.toJSON {
    source_of_truth = "config.json";
    config_store = sqlite "config";
    logs_store = sqlite "logs";
    client = { enforce_auth_on_inference = true; allow_direct_keys = false; disable_content_logging = true; };
    governance = {
      auth_config = { is_enabled = true; admin_username = "admin"; admin_password = "env.BIFROST_ADMIN_PASSWORD"; };
      virtual_keys = [{
        id = "workspace-inference"; name = "workspace-inference";
        value = "env.BIFROST_VM_KEY"; is_active = true;
        provider_configs = [{ provider = "openai"; allowed_models = all; key_ids = all; weight = 1; }];
      }];
    };
    providers.openai = {
      network_config.base_url = "http://${loopback}:${toString adapterPort}";
      keys = [{ id = "codex-adapter"; name = "codex-adapter"; value = "env.CODEX_ADAPTER_KEY"; models = all; weight = 1; }];
    };
  });
  # The two services may start simultaneously. Publish complete, private key
  # files via atomic link; never interpolate their values into the Nix store.
  prepare = ''
    set -eu
    umask 077
    state=${lib.escapeShellArg dir}
    mkdir -p "$state"; cd "$state"
    secret() {
      if [[ ! -e "$1" ]]; then
        local tmp; tmp=$(mktemp .secret.XXXXXX)
        { printf %s "$2"; ${pkgs.openssl}/bin/openssl rand -hex 32; } > "$tmp"
        ln "$tmp" "$1" || test -s "$1"
        rm -f "$tmp"
      fi
      test -s "$1"
    }
    secret adapter-key ""
  '';
  gateway = pkgs.writeShellScript "bifrost-gateway" ''
    ${prepare}
    secret admin-password ""
    mkdir -p ${endpoint.virtualKeyDir}
    secret ${virtualKey} sk-bf-
    export BIFROST_ADMIN_PASSWORD=$(<admin-password) BIFROST_VM_KEY=$(<${virtualKey}) CODEX_ADAPTER_KEY=$(<adapter-key)
    ${pkgs.coreutils}/bin/install -m600 ${gatewayConfig} config.json
    exec ${lib.getExe cfg.package} -host ${loopback} -port ${toString gatewayPort} -app-dir "$state"
  '';
  adapterTemplate = pkgs.writeText "codex-adapter.json" (builtins.toJSON {
    config-version = 8;
    server = { host = loopback; port = adapterPort; };
    oauth.auth-dir = "${dir}/oauth";
    management.disable-control-panel = true;
  });
  adapter = pkgs.writeShellScript "bifrost-codex-adapter" ''
    ${prepare}
    tmp=$(mktemp adapter.XXXXXX)
    ${pkgs.jq}/bin/jq --rawfile key adapter-key '.access["api-keys"] = [($key | rtrimstr("\n"))]' ${adapterTemplate} > "$tmp"
    mv "$tmp" adapter.yaml
    exec ${lib.getExe packages.cliproxyapi} -config "$state/adapter.yaml" "$@"
  '';
  login = pkgs.writeShellScriptBin "bifrost-codex-login" ''
    # Browser login by default; pass -codex-device-login for a headless host.
    exec ${adapter} "''${@:--codex-login}"
  '';
  services = { bifrost = gateway; bifrost-codex = adapter; };
in {
  options.services.bifrost = {
    enable = lib.mkEnableOption "the host-local Bifrost gateway and ChatGPT subscription adapter";
    package = lib.mkOption {
      type = lib.types.package;
      default = if pkgs.stdenv.hostPlatform.isDarwin then packages.bifrost.overrideAttrs (old: {
        meta = old.meta // { platforms = old.meta.platforms ++ [ "aarch64-darwin" ]; };
      }) else packages.bifrost;
      description = "Bifrost gateway executable for the host.";
    };
  };
  config = lib.mkIf cfg.enable {
    home.packages = [ login ];
    launchd.agents = lib.mkIf pkgs.stdenv.hostPlatform.isDarwin (lib.mapAttrs (_: program: {
      enable = true;
      config = { ProgramArguments = [ "${program}" ]; RunAtLoad = true; KeepAlive = true; ThrottleInterval = 10; };
    }) services);
    systemd.user.services = lib.mkIf pkgs.stdenv.hostPlatform.isLinux (lib.mapAttrs (name: program: {
      Unit.Description = "Host ${name} service";
      Service = { ExecStart = "${program}"; Restart = "on-failure"; RestartSec = 10; };
      Install.WantedBy = [ "default.target" ];
    }) services);
  };
}
