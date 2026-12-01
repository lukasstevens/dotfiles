{ pkgs, lib, ... }:
let
  reap = "${pkgs.callPackage ../../../pkgs/workspace-vm/tool.nix {}}/bin/workspace-vm";
in lib.mkMerge [
  (lib.mkIf pkgs.stdenv.isDarwin {
    launchd.agents.workspace-vm-reap = {
      enable = true;
      config = { ProgramArguments = [ reap "reap" ]; StartInterval = 60; };
    };
  })
  (lib.mkIf pkgs.stdenv.isLinux {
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
