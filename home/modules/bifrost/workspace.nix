# Optional composition for pi-vm; neither the VM nor the Pi module imports this.
{ config, ... }:
let
  endpoint = import ./endpoint.nix;
  keyMount = "/run/bifrost";
in {
  workspaceVM.hostShares = [{ hostPath = "${endpoint.stateDir}/${endpoint.virtualKeyDir}"; guestPath = keyMount; }];
  workspaceVM.portForwards = [{ guestPort = endpoint.gatewayPort; hostPort = endpoint.gatewayPort; }];
  # Redirecting the built-in provider keeps Pi's model catalog and metadata.
  home-manager.users.${config.workspaceVM.guestUser}.home.file.".pi/agent/models.json".text = builtins.toJSON {
    providers.openai = {
      baseUrl = "http://${endpoint.loopback}:${toString endpoint.gatewayPort}/openai/v1";
      apiKey = "!cat ${keyMount}/${endpoint.virtualKeyFile}";
    };
  };
}
