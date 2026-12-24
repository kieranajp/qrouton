cask "qrouton" do
  version "0.20.1"
  sha256 "1a71cf5a9400f47ce4e271d84c552fb7f041841e0488df01760f47fd9570c0c4"

  url "https://github.com/kieranajp/qrouton/releases/download/v0.20.1/qrouton-0.20.1-macos-universal.zip"
  name "qrouton"
  desc "Multi-repository workspace manager for coding agents"
  homepage "https://github.com/kieranajp/qrouton"

  depends_on macos: :monterey

  app "qrouton.app"
  binary "#{appdir}/qrouton.app/Contents/MacOS/qrouton"
end
