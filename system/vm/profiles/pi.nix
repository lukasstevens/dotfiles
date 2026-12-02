{ pkgs, config, utils, ... }:
let
  user = config.workspaceVM.guestUser;
  activation = "home-manager-${utils.escapeSystemdPath user}.service";
in {
  workspaceVM.command = [ "pi" ];
  workspaceVM.packages = with pkgs; [
    curl diffutils fd file findutils gawk git gnugrep gnupatch gnused gnutar gzip jq less
    perl procps python3 ripgrep tree unzip wget which xz zip zstd
  ];
  home-manager = {
    useGlobalPkgs = true;
    useUserPackages = true;
    users.${user} = {
      imports = [ ../../../home/modules/pi ];
      home.stateVersion = "26.05";
      programs.bash.enable = true;
      programs.pi = {
        enable = true;
        isabelle.enable = true;
      };
    };
  };
  # The first SSH session needs Pi's files in the newly mounted guest home.
  systemd.services."sshd@" = {
    requires = [ activation ];
    after = [ activation ];
  };
}
