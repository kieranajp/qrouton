cask "qrouton" do
  version "1.0.0"
  sha256 "424558ae8e1ec752289cbef1b10497e34c7fb34e0556fe20cd7bd9a9c4ebb22f"

  url "https://github.com/kieranajp/qrouton/releases/download/v1.0.0/qrouton-1.0.0-macos-universal.zip"
  name "qrouton"
  desc "Multi-repository workspace manager for coding agents"
  homepage "https://github.com/kieranajp/qrouton"

  depends_on macos: :tahoe

  app "qrouton.app"
  binary "#{appdir}/qrouton.app/Contents/MacOS/qrouton"
end
