# Non-secret, generation-specific data shared by the guest module and host CLI.
{ cfg, lib }:
let
  bash = "/run/current-system/sw/bin/bash";
  cd = "cd ${lib.escapeShellArg cfg.workMount} && ";
in {
  version = 1;
  inherit (cfg) guestUser sshPort portForwards;
  sessionCommand = "exec ${bash} -lc " + lib.escapeShellArg (cd + "exec " + lib.escapeShellArgs cfg.command);
  shellCommand = cd + "exec ${bash} -l";
  auth = {
    directory = "keys";
    image = "auth.img";
    sizeMiB = 8;
    fsType = "ext4";
    keyType = "ed25519";
    hostKey = "host";
    clientPublicKey = "client.pub";
  };
  hostShares = lib.imap0 (index: share: {
    inherit (share) hostPath;
    placeholder = "/__workspace_vm_host_share_${toString index}__";
  }) cfg.hostShares;
  device = {
    sharePlaceholder = "/__workspace_vm_cwd__";
    macPlaceholder = "02:00:00:00:00:fe";
    interfaceId = "eth0";
  };
}
