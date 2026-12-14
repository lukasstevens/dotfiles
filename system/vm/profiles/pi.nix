{ pkgs, config, utils, ... }:
let
  user = config.workspaceVM.guestUser;
  activation = "home-manager-${utils.escapeSystemdPath user}.service";
  # Host services reached from the guest over forwarded loopback ports.
  bifrost = import ../../../home/modules/bifrost/endpoint.nix;
  meridian = import ../../../home/modules/meridian/endpoint.nix;
  bifrostKeyMount = "/run/bifrost";
in {
  workspaceVM.command = [ "pi" ];
  workspaceVM.packages = with pkgs; [
    curl diffutils fd file findutils gawk git gnugrep gnupatch gnused gnutar gzip jq less
    perl procps python3 ripgrep tree unzip wget which xz zip zstd
  ];
  workspaceVM.hostShares = [{ hostPath = "${bifrost.stateDir}/${bifrost.virtualKeyDir}"; guestPath = bifrostKeyMount; }];
  workspaceVM.portForwards = [
    { guestPort = bifrost.gatewayPort; hostPort = bifrost.gatewayPort; }
    { guestPort = meridian.port; hostPort = meridian.port; }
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
        meridian.enable = true; # Session-affinity extension.
        # Redirecting the built-in providers keeps Pi's model catalog and metadata.
        providers.openai = {
          baseUrl = "http://${bifrost.loopback}:${toString bifrost.gatewayPort}/openai/v1";
          apiKey = "!cat ${bifrostKeyMount}/${bifrost.virtualKeyFile}";
        };
        providers.anthropic = {
          baseUrl = "http://${meridian.host}:${toString meridian.port}";
          apiKey = "x";
          headers."x-meridian-agent" = "pi";
        };
      };
    };
  };
  # The first SSH session needs Pi's files in the newly mounted guest home.
  systemd.services."sshd@" = {
    requires = [ activation ];
    after = [ activation ];
  };
}
