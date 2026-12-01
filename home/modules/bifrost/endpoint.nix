# Deployment contract shared by the host services and the pi-vm integration.
{
  loopback = "127.0.0.1";
  gatewayPort = 8080;
  adapterPort = 8317;
  # Relative to the host home directory. The key directory is the only part
  # of the state that is mounted in workspace VMs.
  stateDir = ".local/state/bifrost";
  virtualKeyDir = "workspace";
  virtualKeyFile = "virtual-key";
}
