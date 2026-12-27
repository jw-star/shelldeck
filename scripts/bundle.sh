#!/bin/zsh
# Builds target/ShellDeck.app. Usage: scripts/bundle.sh [debug|release]
set -euo pipefail
cd "${0:A:h}/.."
profile=${1:-release}
if [[ $profile == release ]]; then cargo build --release; else cargo build; fi
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
app=target/ShellDeck.app
mkdir -p $app/Contents/MacOS $app/Contents/Resources
# Replace rather than overwrite: macOS kills a signed binary modified in place.
cp target/$profile/shelldeck $app/Contents/MacOS/shelldeck.new
mv -f $app/Contents/MacOS/shelldeck.new $app/Contents/MacOS/shelldeck
[[ -f assets/ShellDeck.icns ]] && cp assets/ShellDeck.icns $app/Contents/Resources/
cat > $app/Contents/Info.plist <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>dev.shelldeck.app</string>
  <key>CFBundleName</key><string>ShellDeck</string>
  <key>CFBundleDisplayName</key><string>ShellDeck</string>
  <key>CFBundleExecutable</key><string>shelldeck</string>
  <key>CFBundleIconFile</key><string>ShellDeck</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>CFBundleDevelopmentRegion</key><string>zh_CN</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
# macOS ties keychain access to the signature. An ad-hoc one changes with every
# build, so it asks again after each update; a real identity avoids that.
codesign --force --sign "${SHELLDECK_SIGN_IDENTITY:--}" $app
echo "$app"
