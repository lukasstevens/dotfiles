{ pkgs, lib, ... }:
{
  services.meridian.enable = true;

  home.packages = with pkgs; [
    nerd-fonts.hack
  ];

  home.sessionPath = [
    "/opt/homebrew/bin"
  ];

  # Darwin uses the homebrew cask 
  programs.firefox.package = lib.mkForce null;

  home.file.".latexmkrc".text = "$pdf_previewer = 'open %S';\n";

  programs.zsh.shellAliases = {
    setclip = "pbcopy";
    getclip = "pbpaste";
    ls = "ls -G";
  };

  # Matches the application path used by skhd in darwin/configuration.nix.
  # Copies instead of store links, so that Spotlight indexes the applications.
  targets.darwin.copyApps.enable = true;
  targets.darwin.linkApps.enable = false;
}
