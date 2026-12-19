{
  description = "EmuFleet, an Android emulator manager, from its release AppImage";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { self, nixpkgs }:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
      lib = nixpkgs.lib;

      # The release workflow rewrites this line for each release.
      release = { version = "0.2.0"; hash = "sha256-/C1Fmfed2vW39Bv/XOPM6CoUUBdCnhgrOknLOK/nM/E="; };

      src = pkgs.fetchurl {
        url = "https://github.com/loruorg/emufleet/releases/download/v${release.version}/EmuFleet_${release.version}_amd64.AppImage";
        inherit (release) hash;
      };
      contents = pkgs.appimageTools.extract {
        pname = "emufleet";
        inherit (release) version;
        inherit src;
      };

      emufleet = pkgs.appimageTools.wrapType2 {
        pname = "emufleet";
        inherit (release) version;
        inherit src;

        # The Android emulator that EmuFleet downloads runs inside this
        # environment too, so its system libraries belong here.
        extraPkgs =
          pkgs: with pkgs; [
            alsa-lib
            dbus
            expat
            fontconfig
            freetype
            libdrm
            libGL
            libpulseaudio
            libxkbcommon
            libxkbfile
            libbsd
            libpng
            nspr
            nss
            vulkan-loader
            xdg-utils
            zlib
            libx11
            libxcomposite
            libxcursor
            libxdamage
            libxext
            libxfixes
            libxi
            libxrandr
            libxrender
            libxtst
            libxcb
            xcbutilimage
            xcbutilkeysyms
            xcbutilrenderutil
            xcbutilwm
          ];

        extraInstallCommands = ''
          install -Dm444 ${contents}/EmuFleet.desktop $out/share/applications/emufleet.desktop
          substituteInPlace $out/share/applications/emufleet.desktop --replace-fail 'Exec=emufleet' "Exec=$out/bin/emufleet"
          cp -r ${contents}/usr/share/icons $out/share/icons
        '';

        meta = {
          description = "Android emulator manager";
          homepage = "https://emufleet.com";
          license = lib.licenses.mit;
          platforms = [ system ];
          mainProgram = "emufleet";
          sourceProvenance = [ lib.sourceTypes.binaryNativeCode ];
        };
      };
    in
    {
      packages.${system} = {
        inherit emufleet;
        default = emufleet;
      };
      apps.${system}.default = {
        type = "app";
        program = lib.getExe emufleet;
        meta.description = "Run EmuFleet";
      };
    };
}
