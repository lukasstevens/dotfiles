{ config, lib, pkgs, ... }:
let
  cfg = config.workspaceVM;
  contract = import ./contract.nix { inherit cfg lib; };
  contractFile = pkgs.writeText "workspace-vm-contract.json" (builtins.toJSON contract);
  authMount = "/run/workspace-auth";
  sshDir = "/run/workspace-ssh";
  host = config.microvm.vmHostPackages;
  darwin = host.stdenv.hostPlatform.isDarwin;
  proto = if darwin then "virtiofs" else "9p";
  exe = if darwin then "vfkit" else "qemu-system-${host.stdenv.hostPlatform.parsed.cpu.name}";
  hypervisor = if darwin then host.vfkit else host.qemu_kvm;
  tool = host.callPackage ../../pkgs/workspace-vm/tool.nix {};
  adapter = host.writeShellScriptBin exe ''
    exec ${tool}/bin/workspace-vm device ${contractFile} ${hypervisor}/bin/${exe} "$@"
  '';
in {
  options.workspaceVM = {
    guestUser = lib.mkOption { type = lib.types.strMatching "[a-z_][a-z0-9_-]*"; default = "agent"; };
    workMount = lib.mkOption { type = lib.types.strMatching "/.+"; default = "/work"; };
    portForwards = lib.mkOption {
      description = "TCP ports on guest loopback forwarded over SSH to host loopback.";
      default = [];
      type = lib.types.listOf (lib.types.submodule {
        options = {
          guestPort = lib.mkOption { type = lib.types.port; };
          hostPort = lib.mkOption { type = lib.types.port; };
        };
      });
    };
    hostShares = lib.mkOption {
      description = "Directories below the host home directory mounted read-only in the guest; created if missing.";
      default = [];
      type = lib.types.listOf (lib.types.submodule {
        options = {
          hostPath = lib.mkOption { type = lib.types.strMatching "[A-Za-z0-9._-]+(/[A-Za-z0-9._-]+)*"; };
          guestPath = lib.mkOption { type = lib.types.strMatching "/.+"; };
        };
      });
    };
    sshPort = lib.mkOption { type = lib.types.port; default = 22; };
    command = lib.mkOption { type = lib.types.nonEmptyListOf lib.types.str; };
    packages = lib.mkOption {
      type = lib.types.listOf lib.types.package;
      default = [];
      description = "Tools in the immutable guest store shared by all workspaces.";
    };
    environment = lib.mkOption {
      type = lib.types.attrsOf lib.types.str;
      default = {};
      description = "Non-secret environment of guest login sessions (public Nix store).";
    };
    uid = lib.mkOption { type = lib.types.ints.positive; default = if darwin then 501 else 1000; };
  };
  config = {
    assertions = [{
      assertion = let ports = map (f: f.guestPort) cfg.portForwards; in
        lib.allUnique ports && lib.all (port: port >= 1024 && port != cfg.sshPort) ports
        && lib.all (f: f.hostPort > 0) cfg.portForwards;
      message = "workspaceVM.portForwards needs distinct, unprivileged guest ports other than the SSH port and nonzero host ports";
    }];
    system.build.workspaceContract = contractFile;
    # The pinned microvm.nix vfkit helper sends bare JSON to an HTTP socket.
    # Keep the fix in the runner so manual stop and idle reaping use it alike.
    system.build.workspaceRunner = if !darwin then config.microvm.declaredRunner else
      let shutdown = host.writeShellScript "vfkit-shutdown" ''
        exec ${host.curl}/bin/curl -q --silent --show-error --fail-with-body --noproxy '*' \
          --unix-socket ${lib.escapeShellArg config.microvm.socket} \
          --json '{"state":"Stop"}' http://localhost/vm/state
      ''; in host.symlinkJoin {
        name = "workspace-vfkit-runner";
        paths = [ config.microvm.declaredRunner ];
        postBuild = ''
          ln -sfn ${shutdown} "$out/bin/microvm-shutdown"
        '';
      };
    # The generation key includes the guest store disk. A changed contract
    # must not silently reuse credentials/disks prepared for an older layout.
    environment.etc."workspace-vm/contract.json".source = contractFile;
    system.stateVersion = "26.05";
    networking.hostName = "pi-workspace";
    networking.useDHCP = true;
    nix.enable = true;
    nix.settings.experimental-features = [ "nix-command" "flakes" ];
    nix.settings.build-dir = "/nix/.rw-store/build";
    # /tmp is a disk volume so that temporary files do not consume guest memory.
    boot.tmp.cleanOnBoot = true;
    systemd.tmpfiles.rules = [ "d /nix/.rw-store/build 0755 root root -" ];
    environment.systemPackages = cfg.packages;
    environment.sessionVariables = cfg.environment;
    users.users.${cfg.guestUser} = {
      inherit (cfg) uid;
      isNormalUser = cfg.uid >= 1000;
      isSystemUser = cfg.uid < 1000; # Darwin file owners commonly start at 501.
      group = "users";
      home = "/home/${cfg.guestUser}";
      createHome = true;
      shell = pkgs.bashInteractive;
    };
    # Activation creates the home and initializes the Nix DB. Mount both before
    # activation so neither is accidentally initialized on the temporary root.
    fileSystems = {
      "/home".neededForBoot = true;
      "/nix/var".neededForBoot = true;
    } // lib.genAttrs ([ authMount ] ++ map (share: share.guestPath) cfg.hostShares) (_: {
      options = [ "ro" "nosuid" "nodev" "noexec" ];
    });
    services.openssh = {
      enable = true;
      startWhenNeeded = true;
      openFirewall = !darwin;
      generateHostKeys = false;
      ports = [ contract.sshPort ];
      hostKeys = [{ type = contract.auth.keyType; path = "${sshDir}/${contract.auth.hostKey}"; }];
      authorizedKeysFiles = lib.mkForce [ "${sshDir}/${contract.auth.clientPublicKey}" ];
      settings = {
        PermitRootLogin = "no";
        PasswordAuthentication = false;
        KbdInteractiveAuthentication = false;
        AllowUsers = [ cfg.guestUser ];
      };
    };
    # VZ exposes this listener as a host-private Unix socket. QEMU forwards
    # a workspace-specific loopback TCP port instead (no public host bind).
    boot.kernelParams = [ "systemd.ssh_auto=no" ]; # We explicitly own the sshd listener.
    boot.kernelModules = lib.optionals darwin [ "vmw_vsock_virtio_transport" ];
    systemd.sockets.sshd.socketConfig.ListenStream = lib.mkIf darwin (lib.mkForce [ "vsock::${toString contract.sshPort}" ]);
    systemd.services."sshd@" = {
      requires = [ "workspace-ssh-identity.service" ];
      after = [ "workspace-ssh-identity.service" ];
    };
    systemd.services.workspace-ssh-identity = {
      unitConfig.RequiresMountsFor = authMount;
      serviceConfig = { Type = "oneshot"; RemainAfterExit = true; };
      script = ''
        install -d -m0755 ${sshDir}
        install -m0600 ${authMount}/${contract.auth.hostKey} ${sshDir}/
        install -m0644 ${authMount}/${contract.auth.clientPublicKey} ${sshDir}/
      '';
    };
    microvm = {
      hypervisor = if darwin then "vfkit" else "qemu";
      vfkit.package = lib.mkIf darwin adapter;
      qemu.package = lib.mkIf (!darwin) adapter;
      vcpu = 2;
      mem = 4096;
      socket = "hv-control.sock";
      storeOnDisk = true;
      writableStoreOverlay = "/nix/.rw-store";
      volumes = [
        { image = "nix-store-overlay.img"; label = "nix-store-overlay"; mountPoint = "/nix/.rw-store"; size = 16384; }
        { image = "nix-state.img"; label = "nix-state"; mountPoint = "/nix/var"; size = 512; }
        # Sparse images: sizes are ceilings, not reservations on the host.
        # The launcher runs each generation in a subdirectory of the workspace
        # state directory. Home lives one level up so that it outlives guest
        # rebuilds, as does /tmp, which is emptied at boot and so need not be
        # recreated; the other images belong to one guest store.
        { image = "../home.img"; label = "home"; mountPoint = "/home"; size = 32768; }
        { image = "../tmp.img"; label = "tmp"; mountPoint = "/tmp"; size = 16384; }
        { image = "${contract.auth.directory}/${contract.auth.image}"; mountPoint = authMount; autoCreate = false; readOnly = true; inherit (contract.auth) fsType; size = contract.auth.sizeMiB; }
      ];
      interfaces = [{ type = "user"; id = contract.device.interfaceId; mac = contract.device.macPlaceholder; }];
      shares = [{
        inherit proto;
        source = contract.device.sharePlaceholder;
        tag = "workspace";
        mountPoint = cfg.workMount;
      }] ++ lib.imap0 (index: share: {
        inherit proto;
        source = (builtins.elemAt contract.hostShares index).placeholder;
        tag = "host${toString index}";
        mountPoint = share.guestPath;
        readOnly = true; # Enforced by QEMU; vfkit relies on the read-only guest mount.
      }) cfg.hostShares;
    };
  };
}
