# Homebrew cask template, filled at release: the Release workflow sets `version`
# and `sha256` (the SHA-256 of Rashy-macOS.dmg as listed in SHA256SUMS) and
# attaches the filled rashy.rb to the release. The zero placeholder below
# never matches a real download, so an unfilled cask fails closed.
#
# The lines between the two caveat markers are dropped by
# scripts/ci/fill_cask.py --notarized, for a release whose DMG is signed with a
# Developer ID, notarized and stapled. The marker lines themselves are always
# removed.
cask "rashy" do
  version "0.0.0"
  sha256 "0000000000000000000000000000000000000000000000000000000000000000"

  url "https://github.com/eniyos/rashy/releases/download/v#{version}/Rashy-macOS.dmg",
      verified: "github.com/eniyos/rashy/"
  name "Rashy"
  desc "Open-source voice and screen agent that clicks and types in your apps"
  homepage "https://eniyos.github.io/rashy/"

  livecheck do
    url :url
    strategy :github_latest
  end

  depends_on arch: :arm64
  depends_on macos: ">= :sonoma"

  app "Rashy.app"

  zap trash: [
    "~/.config/rashy",
    "~/.rashy",
    "~/Library/Application Support/Rashy",
    "~/Library/Logs/Rashy",
    "~/Library/Preferences/__BUNDLE_ID__.plist",
  ]

  # __UNNOTARIZED_CAVEAT_START__
  caveats <<~EOS
    Rashy is not notarized yet. The first time you open it, macOS blocks it:
    open System Settings > Privacy & Security and click Open Anyway.
  EOS
  # __UNNOTARIZED_CAVEAT_END__
end
