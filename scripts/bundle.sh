#!/bin/sh
# Build Stamp.app (menu-bar only, ad-hoc signed) into target/Stamp.app.
# Usage: scripts/bundle.sh [--install]   (--install copies it to /Applications)
set -eu
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --release
APP=target/Stamp.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS"
cp target/release/stamp "$APP/Contents/MacOS/stamp"
cat > "$APP/Contents/Info.plist" <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Stamp</string>
  <key>CFBundleDisplayName</key><string>Stamp</string>
  <key>CFBundleIdentifier</key><string>dev.stamp.app</string>
  <key>CFBundleExecutable</key><string>stamp</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSScreenCaptureUsageDescription</key><string>Stamp captures the screen when you press its shortcut.</string>
</dict>
</plist>
EOF
codesign --force --deep --sign - "$APP"
echo "built $APP"
if [ "${1:-}" = "--install" ]; then
  rm -rf /Applications/Stamp.app
  cp -R "$APP" /Applications/Stamp.app
  echo "installed /Applications/Stamp.app"
fi
