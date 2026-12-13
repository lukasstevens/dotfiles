{ pkgs, lib, workspaceOutputs, ... }:
let
  reap = "${pkgs.callPackage ../../../pkgs/workspace-vm/tool.nix {}}/bin/workspace-vm";
  launchers = workspaceOutputs pkgs.stdenv.hostPlatform.system;
in lib.mkMerge [
  { home.packages = [ launchers.workspace-vm launchers.pi-vm ]; }
  (lib.mkIf pkgs.stdenv.hostPlatform.isDarwin {
    launchd.agents.workspace-vm-reap = {
      enable = true;
      config = { ProgramArguments = [ reap "reap" ]; StartInterval = 60; };
    };
  })
  (lib.mkIf pkgs.stdenv.hostPlatform.isLinux {
    systemd.user.services.workspace-vm-reap = {
      Unit.Description = "Reap idle workspace VMs";
      Service = { Type = "oneshot"; ExecStart = "${reap} reap"; };
    };
    systemd.user.timers.workspace-vm-reap = {
      Unit.Description = "Check for idle workspace VMs";
      Timer = { OnStartupSec = "1min"; OnUnitInactiveSec = "1min"; };
      Install.WantedBy = [ "timers.target" ];
    };
  })
]
