{
  description = "Multi-machine NixOS and macOS setup";

  inputs = {
    self.submodules = true;

    nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.05";
    nixpkgs-unstable.url = "github:NixOS/nixpkgs/nixos-unstable";

    nix-packages = {
      url = "path:./inputs/nix-packages";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    agent-sandbox = {
      url = "path:./inputs/agent-sandbox.nix";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    home-manager = {
      url = "github:nix-community/home-manager/release-26.05";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    nix-darwin = {
      url = "github:nix-darwin/nix-darwin/nix-darwin-26.05";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    nix-rosetta-builder = {
      url = "github:cpick/nix-rosetta-builder";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    microvm = {
      url = "github:microvm-nix/microvm.nix";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    # The upstream v2.3.2 flake still uses v1 UI/vendor hashes. Pin the
    # corrected upstream nixpkgs package without updating the host package set.
    bifrostPkgs.url = "github:NixOS/nixpkgs/9cf156af3b25efa92a0e85ea7c56c9294eed1301";

    meridian.url = "github:rynfar/meridian";

    base16.url = "github:SenchoPens/base16.nix";

    firefox-addons = {
      url = "gitlab:rycee/nur-expressions?dir=pkgs/firefox-addons";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = inputs @ { nixpkgs, nixpkgs-unstable, home-manager, nix-darwin, nix-rosetta-builder, ... }:
    let
      username = "lukas";

      # Available to both system modules and Home Manager via useGlobalPkgs.
      unstableOverlay = final: prev: {
        unstable = import nixpkgs-unstable {
          system = final.stdenv.hostPlatform.system;
        };
      };

      linuxOverlay = final: prev: {
        fcitx-engines = prev.fcitx5;
        waybar = prev.waybar.override { pulseSupport = true; };
        rofi = prev.rofi.override {
          plugins = [ prev.rofi-emoji ];
        };
      };

      workspaceOutputs = hostSystem:
        let
          host = nixpkgs.legacyPackages.${hostSystem};
          system = if host.stdenv.isDarwin then "aarch64-linux" else hostSystem;
          guest = nixpkgs.lib.nixosSystem {
            inherit system;
            modules = [
              inputs.microvm.nixosModules.microvm
              home-manager.nixosModules.home-manager
              ./system/vm/default.nix
              ./system/vm/profiles/pi.nix
              ./home/modules/bifrost/workspace.nix
              {
                nixpkgs.overlays = [ inputs.nix-packages.overlays.default ];
                nix.registry.nixpkgs.flake = nixpkgs;
                microvm.vmHostPackages = host;
              }
            ];
          };
          vm = guest.config.microvm;
          launcher = arguments: host.callPackage ./pkgs/workspace-vm ({
            contract = guest.config.system.build.workspaceContract;
            runner = guest.config.system.build.workspaceRunner;
            storeDisk = vm.storeDisk;
          } // arguments);
        in {
          pi-vm-store = vm.storeDisk;
          pi-vm = launcher { launcherName = "pi-vm"; sessionAlias = "pi"; };
          # The same VM, opening a guest shell unless a subcommand is given.
          workspace-vm = launcher { defaultAction = "shell"; };
        };

      mkHomeManager = { hostname, extraHomeConfigurations }: {
        home-manager = {
          useGlobalPkgs = true;
          useUserPackages = true;
          backupFileExtension = "bak";
          extraSpecialArgs = {
            inherit nixpkgs username hostname workspaceOutputs;
            inherit (inputs) agent-sandbox base16 bifrostPkgs firefox-addons meridian;
          };
          users.${username} = {
            home.username = username;
            imports = [ ./home/common.nix ] ++ extraHomeConfigurations;
          };
        };
      };

      mkHost = { system, hostname, extraConfigurations, extraHomeConfigurations }:
        nixpkgs.lib.nixosSystem {
          inherit system;
          specialArgs = { inherit username hostname; };
          modules = [
            {
              nixpkgs.overlays = [ unstableOverlay inputs.nix-packages.overlays.default linuxOverlay ];
              networking.hostName = hostname;
            }
            ./system/configuration.nix
            home-manager.nixosModules.home-manager
            (mkHomeManager { inherit hostname extraHomeConfigurations; })
          ] ++ extraConfigurations;
        };

      mkDarwinHost = { system, hostname, extraConfigurations, extraHomeConfigurations }:
        nix-darwin.lib.darwinSystem {
          specialArgs = { inherit inputs username hostname; };
          modules = [
            {
              nixpkgs.hostPlatform = system;
              nixpkgs.overlays = [ unstableOverlay inputs.nix-packages.overlays.default ];
              networking.hostName = hostname;
            }
            nix-rosetta-builder.darwinModules.default
            home-manager.darwinModules.home-manager
            (mkHomeManager { inherit hostname extraHomeConfigurations; })
          ] ++ extraConfigurations;
        };
    in {
      packages = nixpkgs.lib.genAttrs [ "aarch64-darwin" "aarch64-linux" "x86_64-linux" ] workspaceOutputs;

      devShells = nixpkgs.lib.genAttrs
        [ "x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin" ]
        (system:
          let
            pkgs = import nixpkgs {
              inherit system;
              overlays = [ inputs.nix-packages.overlays.default ];
            };
            pi = import ./home/modules/pi/package.nix { inherit pkgs; };
            piSessionDir = "$HOME/.local/state/pi/dotfiles/sessions";
            pi-sandboxed = import ./home/modules/pi/sandbox.nix {
              inherit pkgs pi;
              inherit (inputs) agent-sandbox;
              meridianEnabled = pkgs.stdenv.hostPlatform.isDarwin;
              sessionDir = piSessionDir;
              extraRwDirs = [
              ];
            };
          in {
            default = pkgs.mkShell {
              packages = [ pi-sandboxed ];
              shellHook = ''
                mkdir -p "${piSessionDir}"
              '';
            };
          });

      nixosConfigurations = {
        nixps = mkHost {
          system = "x86_64-linux";
          hostname = "nixps";
          extraConfigurations = [ ./system/nixps/configuration.nix ];
          extraHomeConfigurations = [ ./home/linux.nix ./home/devices/nixps.nix ];
        };

        nixtop = mkHost {
          system = "x86_64-linux";
          hostname = "nixtop";
          extraConfigurations = [ ./system/nixtop/configuration.nix ];
          extraHomeConfigurations = [ ./home/linux.nix ./home/devices/nixtop.nix ];
        };
      };

      darwinConfigurations."Lukass-MacBook-Pro" = mkDarwinHost {
        system = "aarch64-darwin";
        hostname = "Lukass-MacBook-Pro";
        extraConfigurations = [ ./system/darwin/configuration.nix ];
        extraHomeConfigurations = [ ./home/darwin.nix ./home/devices/mac.nix ];
      };
    };
}
