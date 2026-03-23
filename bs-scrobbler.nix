{
  lib,
  rustPlatform,
  pkg-config,
  openssl,
}:
rustPlatform.buildRustPackage {
  pname = "bs-scrobbler";
  version = "0.1";
  src = ./.;

  nativeBuildInputs = [ pkg-config ];
  buildInputs = [ openssl ];

  cargoLock.lockFile = ./Cargo.lock;

  meta = with lib; {
    description = "listenbrainz scrobbler for beatsaber";
    homepage = "https://github.com/WeraPea/bs-scrobbler";
    licence = licenses.gpl3Plus;
  };
}
