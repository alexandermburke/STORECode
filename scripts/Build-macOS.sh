#!/bin/bash
# Build and zip the native app for this Mac.
set -euo pipefail
cd "$(dirname "$0")/.."
[[ "$(uname -s)" == Darwin ]] || { echo "Run on macOS." >&2; exit 1; }
if ! command -v cargo >/dev/null && [[ -f "$HOME/.cargo/env" ]]; then
    source "$HOME/.cargo/env"
fi

cargo build --locked --release -p store_code --target-dir target
package=$(cargo pkgid --locked -p store_code)
version=${package##*@}
output=target/macos
mkdir -p "$output"
stage=$(mktemp -d "$output/build.XXXXXX")
trap 'rm -rf "$stage"' EXIT
app="$stage/STORE Code.app"
contents="$app/Contents"
icons="$stage/store-code.iconset"
mkdir -p "$contents/MacOS" "$contents/Resources" "$icons"
install -m 755 target/release/store-code "$contents/MacOS/store-code"
install -m 644 LICENSE "$contents/Resources/LICENSE"
for size in 16 32 128 256 512; do
    for scale in 1 2; do
        pixels=$((size * scale))
        suffix=""
        if [[ "$scale" == 2 ]]; then suffix="@2x"; fi
        sips -z "$pixels" "$pixels" crates/app/assets/store-code-macos.png \
            --out "$icons/icon_${size}x${size}${suffix}.png" >/dev/null
    done
done
iconutil -c icns "$icons" -o "$contents/Resources/store-code.icns"
cat > "$contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>STORE Code</string>
    <key>CFBundleDisplayName</key><string>STORE Code</string>
    <key>CFBundleIdentifier</key><string>com.storemanagement.storecode</string>
    <key>CFBundleExecutable</key><string>store-code</string>
    <key>CFBundleIconFile</key><string>store-code.icns</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>NSLocalNetworkUsageDescription</key><string>Connect to the iPhone you pair for STORE Code remote control.</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
plutil -lint "$contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict --verbose "$app"
archive="STORE-Code-macos-$(lipo -archs "$contents/MacOS/store-code").zip"
ditto -c -k --keepParent "$app" "$stage/$archive"
if [[ -d "$output/STORE Code.app" ]]; then
    mv "$output/STORE Code.app" "$stage/previous.app"
fi
mv "$app" "$stage/$archive" "$output/"
(cd "$output" && shasum -a 256 "$archive" > "$archive.sha256")
echo "Built $output/STORE Code.app and $output/$archive"
