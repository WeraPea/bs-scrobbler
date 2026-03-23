{
  inputs = {
    nixpkgs.url = "github:nixos/nixpkgs?ref=nixos-unstable";
    systems.url = "github:nix-systems/default";
  };

  outputs =
    {
      self,
      systems,
      nixpkgs,
      ...
    }:
    let
      eachSystem = nixpkgs.lib.genAttrs (import systems);
      pkgsBySystem = eachSystem (
        system:
        import nixpkgs {
          inherit system;
          overlays = [
            self.overlays.default
          ];
        }
      );
    in
    {
      packages = eachSystem (
        system:
        let
          pkgs = pkgsBySystem.${system};
        in
        {
          inherit (pkgs) bs-scrobbler;
          default = pkgs.bs-scrobbler;
        }
      );
      overlays.default =
        final: prev:
        let
          bs-scrobbler = final.callPackage ./bs-scrobbler.nix { };
        in
        {
          inherit bs-scrobbler;
        };
      devShells = eachSystem (
        system:
        let
          pkgs = pkgsBySystem.${system};
        in
        {
          default = pkgs.mkShell {
            inputsFrom = [
              pkgs.bs-scrobbler
            ];
            packages = with pkgs; [
              rust-analyzer
              clippy
            ];
            RUST_BACKTRACE = 1;
          };
        }
      );
    };
}
