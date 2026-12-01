{ pkgs, config, utils, ... }:
let
  user = config.workspaceVM.guestUser;
  activation = "home-manager-${utils.escapeSystemdPath user}.service";
in {
  workspaceVM.command = [ "pi" ];
  workspaceVM.packages = [ pkgs.git pkgs.gnutar ];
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
