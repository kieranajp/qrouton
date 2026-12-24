cask "qrouton" do
  version "0.19.0"
  sha256 "ec846f5a50d0d9f27061ab48d9db83abbfabb8fa8b179934ea53734c03c72996"

  url "https://github.com/kieranajp/qrouton/releases/download/v0.19.0/qrouton-0.19.0-macos-universal.zip"
  name "qrouton"
  desc "Multi-repository workspace manager for coding agents"
  homepage "https://github.com/kieranajp/qrouton"

  depends_on macos: :monterey

  app "qrouton.app"
  binary "#{appdir}/qrouton.app/Contents/MacOS/qrouton"
end
