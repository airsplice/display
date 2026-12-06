#!/bin/sh
# cargo's runner on macOS (see .cargo/config.toml). `cargo run` starts the
# app from inside a bare app bundle beside the binary, so the menu bar, the
# Dock and the app switcher say "Airsplice Display" rather than the
# binary's name. Tests and examples run as they are.
exe="$1"
shift
[ "$(basename "$exe")" = airsplice-display ] || exec "$exe" "$@"
app="$(dirname "$exe")/Airsplice Display.app/Contents"
mkdir -p "$app/MacOS"
cat > "$app/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleName</key>
	<string>Airsplice Display</string>
	<key>CFBundleExecutable</key>
	<string>airsplice-display</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
</dict>
</plist>
PLIST
ln -f "$exe" "$app/MacOS/airsplice-display"
exec "$app/MacOS/airsplice-display" "$@"
