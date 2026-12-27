cask "qrouton" do
  version "0.21.0"
  sha256 "acfa6a1d9ef30acd5162c69e653c607ad0fd2420b1b4f493222075d36e09c7c4"

  url "https://github.com/kieranajp/qrouton/releases/download/v0.21.0/qrouton-0.21.0-macos-universal.zip"
  name "qrouton"
  desc "Multi-repository workspace manager for coding agents"
  homepage "https://github.com/kieranajp/qrouton"

  depends_on macos: :monterey

  app "qrouton.app"
  binary "#{appdir}/qrouton.app/Contents/MacOS/qrouton"
end
