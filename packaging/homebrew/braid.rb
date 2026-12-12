# Homebrew cask for Braid. The release workflow fills in VERSION and SHA256
# and pushes the result to the Vincent-Shih/homebrew-braid tap.
cask "braid" do
  version "VERSION"
  sha256 "SHA256"

  url "https://github.com/Vincent-Shih/braid/releases/download/v#{version}/Braid-#{version}-macos-universal.zip"
  name "Braid"
  desc "Fast native Git client with a colour-coded commit graph, built with Rust and GPUI"
  homepage "https://github.com/Vincent-Shih/braid"

  livecheck do
    url :url
    strategy :github_latest
  end

  depends_on macos: ">= :big_sur"

  app "Braid.app"
  binary "#{appdir}/Braid.app/Contents/MacOS/braid"

  zap trash: "~/.config/braid"
end
