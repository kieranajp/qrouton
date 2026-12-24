cask "qrouton" do
  version "0.20.0"
  sha256 "a83f0feadb2a06c9e03813d68aa34bd3503bb8722457184b00c6923b2ff31ccb"

  url "https://github.com/kieranajp/qrouton/releases/download/v0.20.0/qrouton-0.20.0-macos-universal.zip"
  name "qrouton"
  desc "Multi-repository workspace manager for coding agents"
  homepage "https://github.com/kieranajp/qrouton"

  depends_on macos: :monterey

  app "qrouton.app"
  binary "#{appdir}/qrouton.app/Contents/MacOS/qrouton"
end
