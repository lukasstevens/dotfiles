{ config, pkgs, lib, username, ... }:

{
  imports = [
  ];

  # Use the systemd-boot EFI boot loader.
  boot.loader.systemd-boot.enable = true;
  boot.loader.efi.canTouchEfiVariables = true;

  networking = {
    networkmanager = {
      enable = true;
      dns = "none";
      plugins = with pkgs; [ networkmanager-openvpn networkmanager-openconnect ];
      ensureProfiles = {
        profiles."UCPH_VPN" = {
          connection = {
            id = "UCPH_VPN";
            type = "vpn";
          };
          vpn = rec {
            gateway = "vpn.ku.dk";
            remote = gateway;

            service-type = "org.freedesktop.NetworkManager.openconnect";
            protocol = "anyconnect";
            useragent = "AnyConnect";
            authtype = "password";
          };
        };
      };
    };

    firewall = {
      allowedTCPPorts = [
        24727 # AusweisApp2
      ];
      allowedUDPPorts = [
        24727 # AusweisApp2
      ];
    };
  };

  i18n = {
    defaultLocale = "en_GB.UTF-8";
    extraLocaleSettings = { LC_TIME = "de_DE.UTF-8"; };
  };

  # Set your time zone.
  time.timeZone = "Europe/Berlin";

  services.timesyncd.enable = true;

  environment.systemPackages = with pkgs; [
    android-tools
    gcc
    gnumake
    git
    networkmanager
    openvpn
    tree
    vim
    wget
  ];

  nix.settings.experimental-features = [ "nix-command" "flakes" ];

  services.udev.packages = [ pkgs.platformio pkgs.openocd ];

  services.gvfs.enable = true;

  programs.firejail.enable = true;

  services.dbus.packages = [ pkgs.dconf ];

  services.printing.enable = true;

  services.dnscrypt-proxy = {
    enable = true;
    settings = {
      ipv6_servers = true;
      require_dnssec = true;
      sources.public-resolvers = {
        urls = [
          "https://raw.githubusercontent.com/DNSCrypt/dnscrypt-resolvers/master/v3/public-resolvers.md"
          "https://download.dnscrypt.info/resolvers-list/v3/public-resolvers.md"
        ];
        cache_file = "/var/lib/dnscrypt-proxy2/public-resolvers.md";
        minisign_key = "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3";
      };
    };
  };

  # Enable pipewire 
  security.rtkit.enable = true;

  services.pipewire = {
    enable = true;
    alsa.enable = true;
    alsa.support32Bit = true;
    pulse.enable = true;
    jack.enable = true;
  };

  xdg.portal = {
    enable = true;
    extraPortals = [ pkgs.xdg-desktop-portal-wlr ];
  };

  services.avahi = {
    enable = true;
    nssmdns4 = true;
    # Renamed from services.avahi.publish.* in NixOS 26.11.
    settings.publish = {
      publish-addresses = true;
      publish-workstation = true;
      disable-user-service-publishing = false;
    };
  };

  virtualisation = {
    docker = {
      enable = true;
      enableOnBoot = false;
    };
    libvirtd = {
      enable = true;
    };
  };

  # Keyrings
  services.gnome.gnome-keyring.enable = true;

  hardware.graphics.enable = true;

  hardware.i2c.enable = true;

  programs.wireshark.enable = true;

  programs.sway.enable = true;

  programs.virt-manager.enable = true;

  # Workaround for EDITOR being overwritten: https://github.com/nix-community/home-manager/issues/2751
  programs.zsh.enable = true;

  users.mutableUsers = false;
  users.groups.lukas = {};
  users.users.${username} = {
    group = "lukas";
    home = "/home/${username}";
    createHome = true;
    isNormalUser = true;
    extraGroups = [ "adbusers" "audio" "i2c" "networkmanager" "video" "wheel" "wireshark" ];
    hashedPasswordFile = "/etc/nixos/hashed_password_${username}";
    shell = pkgs.zsh;
  };

  # This value determines the NixOS release with which your system is to be
  # compatible, in order to avoid breaking some software such as database
  # servers. You should change this only after NixOS release notes say you
  # should.
  system.stateVersion = lib.mkDefault "21.05"; # Did you read the comment?
}
