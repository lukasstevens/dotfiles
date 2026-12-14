{ config, pkgs, lib, agent-sandbox, ... }:
let
  cfg = config.programs.pi;
  pi = import ./package.nix { inherit pkgs; };
  isabelle = pkgs.isabelle-with-pide-ai;
  piSandboxed = import ./sandbox.nix {
    inherit pkgs pi agent-sandbox;
    meridianEnabled = cfg.meridian.enable;
    inherit (config.home) homeDirectory;
    inherit (config.xdg) configHome;
  };
  server = {
    command = "${isabelle}/bin/isabelle";
    args = [ "pide_mcp" "-p" (toString cfg.isabelle.port) ];
    env.ISABELLE_IDENTIFIER = "Isabelle${isabelle.version}-pi";
    exposure = "direct";
    timeout = 600;
  };
  emptyJson = pkgs.writeText "pi-empty-settings.json" "{}";
in {
  options.programs.pi = {
    enable = lib.mkEnableOption "the Pi coding agent";
    sandbox.enable = lib.mkEnableOption "the separate pi-sandboxed launcher (without Isabelle)";
    meridian.enable = lib.mkOption {
      type = lib.types.bool;
      default = config.services.meridian.enable or false;
      defaultText = lib.literalExpression "config.services.meridian.enable or false";
      description = "Enable Pi's Meridian integration, including in pi-sandboxed when installed.";
    };
    providers = lib.mkOption {
      type = lib.types.attrsOf (lib.types.attrsOf lib.types.anything);
      default = {};
      description = "Provider overrides written to ~/.pi/agent/models.json (managed file if non-empty).";
    };
    isabelle.enable = lib.mkEnableOption "Isabelle skills, MCP server and PIDE AI CLI for non-sandboxed Pi";
    isabelle.port = lib.mkOption {
      type = lib.types.port;
      default = 41235;
      description = "Local port shared by Pi's Isabelle MCP server and pide_ai_cli.";
    };
  };

  config = lib.mkIf cfg.enable {
    home.packages = [ pi ] ++ lib.optional cfg.sandbox.enable piSandboxed
      ++ lib.optionals cfg.isabelle.enable [ isabelle isabelle.pideAiCli ];
    home.sessionVariables = lib.optionalAttrs cfg.isabelle.enable {
      PIDE_AI_PORT = toString cfg.isabelle.port;
    };
    home.sessionPath = lib.mkBefore [ "${config.home.profileDirectory}/bin" ];
    home.file = lib.mkMerge [
      (lib.mkIf cfg.isabelle.enable {
        ".pi/agent/skills/isabelle-pide-ai".source = isabelle.pideAi.skills;
      })
      (lib.mkIf (cfg.providers != {}) {
        ".pi/agent/models.json".text = builtins.toJSON { inherit (cfg) providers; };
      })
      (lib.mkIf cfg.meridian.enable {
        ".pi/agent/extensions/meridian-session-affinity.ts".source = ./meridian-session-affinity.ts;
      })
      (lib.mkIf (cfg.meridian.enable && cfg.sandbox.enable) {
        ".local/state/pi/sandboxed/extensions/meridian-session-affinity.ts".source = ./meridian-session-affinity.ts;
        ".local/state/pi/sandboxed/models.json".source =
          config.lib.file.mkOutOfStoreSymlink "${config.xdg.configHome}/pi/meridian-models.json";
      })
    ];

    # Pi edits these files itself. Merge only the keys this module owns.
    home.activation.piConfiguration = lib.hm.dag.entryAfter [ "writeBoundary" ] ''
      if [[ -z "''${DRY_RUN:-}" ]]; then
        mkdir -p "$HOME/.pi/agent"
        merge_pi_config() {
          local file="$1" source="$1" tmp
          shift
          [[ -e "$source" ]] || source=${emptyJson}
          tmp=$(mktemp "$file.XXXXXX")
          if ${pkgs.jq}/bin/jq "$@" "$source" > "$tmp"; then
            chmod 600 "$tmp"
            mv -f "$tmp" "$file"
          else
            rm -f "$tmp"
            return 1
          fi
        }

        # Selected extensions are already loaded by the composed launcher.
        merge_pi_config "$HOME/.pi/agent/settings.json" '
          def packageSource: if type == "string" then . else .source // "" end;
          .packages = ((.packages // []) | map(select(
            (packageSource | test("^(npm:)?pi-mcp-(extension|adapter)(@|$)|^(npm:)?pi-subagents(@|$)|/pi-subagents$")) | not
          )))
        '
        ${if cfg.isabelle.enable then ''
          merge_pi_config "$HOME/.pi/agent/mcp.json" \
            --argjson server ${lib.escapeShellArg (builtins.toJSON server)} \
            '.mcpServers["isabelle-pide-mcp"] = $server'
        '' else ''
          if [[ -e "$HOME/.pi/agent/mcp.json" ]]; then
            merge_pi_config "$HOME/.pi/agent/mcp.json" 'del(.mcpServers["isabelle-pide-mcp"])'
          fi
        ''}
      fi
    '';
  };
}
