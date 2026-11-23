#!/bin/sh
# 릴리스 빌드 → TunnelBar.app 묶기 → ad-hoc 서명 → 실행 중이면 종료 → 기존 설치 제거 → /Applications 설치 → 실행
set -eu
cd "$(dirname "$0")"
cargo build --release
APP=target/TunnelBar.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS"
cp target/release/tunnelbar "$APP/Contents/MacOS/TunnelBar"
mkdir -p "$APP/Contents/Resources"
cp assets/AppIcon.icns "$APP/Contents/Resources/"
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>local.tunnelbar</string>
  <key>CFBundleName</key><string>TunnelBar</string>
  <key>CFBundleExecutable</key><string>TunnelBar</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
codesign --force --sign - "$APP"
osascript -e 'quit app "TunnelBar"' 2>/dev/null || true
while pgrep -x TunnelBar >/dev/null; do sleep 0.2; done
rm -rf "$HOME/Applications/TunnelBar.app" /Applications/TunnelBar.app
cp -R "$APP" /Applications/
echo "설치: /Applications/TunnelBar.app"
open /Applications/TunnelBar.app
