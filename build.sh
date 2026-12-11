#!/bin/sh
# Puts Rexbox.app in build/. On a release tag it downloads that release's app. Otherwise, or with
# --source, it builds from source, which needs Rust and the Xcode Command Line Tools. --universal
# builds for Apple silicon and Intel, as releases do.
set -eu
cd "$(dirname "$0")"

repo=https://github.com/ugurcancaykara/rexbox
app=build/Rexbox.app
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml)
mkdir -p build

# Amber may fetch only the commit, without tags, so GitHub says which commit the tag is on.
if [ $# -eq 0 ] && git diff --quiet HEAD 2>/dev/null &&
  git ls-remote --tags "$repo" "v$version" | grep -q "^$(git rev-parse HEAD)[[:space:]]"; then
  if curl -fsSL -o build/Rexbox.zip "$repo/releases/download/v$version/Rexbox-$version-macos.zip"; then
    rm -rf "$app"
    ditto -x -k build/Rexbox.zip build
    rm build/Rexbox.zip
    echo "downloaded $app"
    exit 0
  fi
  echo "no release app for v$version yet, building from source" >&2
fi

if [ "${1:-}" = --universal ]; then
  rustup target add aarch64-apple-darwin x86_64-apple-darwin
  cargo build --release --locked --target aarch64-apple-darwin --target x86_64-apple-darwin
  mkdir -p target/universal
  lipo -create -output target/universal/rexbox \
    target/aarch64-apple-darwin/release/rexbox target/x86_64-apple-darwin/release/rexbox
  bin=target/universal/rexbox
else
  cargo build --release --locked
  bin=target/release/rexbox
fi

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin" "$app/Contents/MacOS/rexbox"
cp assets/Rexbox.icns "$app/Contents/Resources/Rexbox.icns"
cat >"$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key><string>rexbox</string>
  <key>CFBundleIconFile</key><string>Rexbox</string>
  <key>CFBundleIdentifier</key><string>io.github.ugurcancaykara.rexbox</string>
  <key>CFBundleName</key><string>Rexbox</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF
codesign --force --sign - "$app"
echo "built $app"
