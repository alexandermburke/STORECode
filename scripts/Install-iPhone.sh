#!/bin/bash
# Local development install only. Xcode manages the selected account and profile.
set -euo pipefail
cd "$(dirname "$0")/.."
if ! xcrun --sdk iphoneos --show-sdk-path >/dev/null 2>&1 || ! xcrun --find devicectl >/dev/null 2>&1; then
    echo "Select full Xcode with iOS support in Xcode Settings > Locations." >&2
    exit 1
fi
if [[ -z "${TEAM_ID:-}" || -z "${DEVICE_ID:-}" ]]; then
    xcrun devicectl list devices
    echo "Set TEAM_ID and DEVICE_ID for your signing team and paired iPhone." >&2
    exit 1
fi
bundle="${BUNDLE_ID:-com.storemanagement.storecode.phone}"
xcodebuild -project ios/STORECode.xcodeproj -scheme STORECode -configuration Debug \
    -destination "platform=iOS,id=$DEVICE_ID" -derivedDataPath target/iphone \
    -allowProvisioningUpdates -allowProvisioningDeviceRegistration \
    DEVELOPMENT_TEAM="$TEAM_ID" PRODUCT_BUNDLE_IDENTIFIER="$bundle" build
xcrun devicectl device install app --device "$DEVICE_ID" target/iphone/Build/Products/Debug-iphoneos/STORECode.app
xcrun devicectl device process launch --device "$DEVICE_ID" "$bundle"
