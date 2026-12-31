#!/bin/sh
# Builds Ballast.app in the repo root. Copy it to /Applications, then grant it
# Full Disk Access (System Settings → Privacy & Security) so protected folders
# like Photos and Group Containers can be measured.
set -e
cd "$(dirname "$0")/.."

BUNDLE_ID=${BUNDLE_ID:-dev.mamad.Ballast}
VERSION=${VERSION:-0.1.0}
BUILD_NUMBER=${BUILD_NUMBER:-1}
# Sparkle reads the appcast from the latest GitHub release (see
# .github/workflows/release.yml). Forks can point it elsewhere.
SPARKLE_FEED_URL=${SPARKLE_FEED_URL:-https://github.com/reloadlife/ballast/releases/latest/download/appcast.xml}
# The key that update archives are checked against: the committed one
# (scripts/sparkle-setup.sh writes it), else the environment. With neither,
# the app is built without one and never checks for updates. Local builds
# (no BUILD_NUMBER given) skip the committed key, so a dev build in the repo
# never offers to replace itself with a release; SPARKLE_DEV=1 opts back in.
if [ -f Resources/sparkle-public-key.txt ] && { [ "$BUILD_NUMBER" != 1 ] || [ -n "${SPARKLE_DEV:-}" ]; }; then
    SPARKLE_PUBLIC_KEY="$(tr -d '[:space:]' < Resources/sparkle-public-key.txt)"
fi
SPARKLE_PUBLIC_KEY=${SPARKLE_PUBLIC_KEY:-}

# Usage data (Sources/Ballast/Telemetry.swift): PostHog's public
# project key ("phc_…") and host, from the committed Resources/telemetry.json
# ({"apiKey": "…", "host": "…"}, see telemetry.example.json), else
# POSTHOG_API_KEY and POSTHOG_HOST. With neither, the app is built without
# them: it never records or sends usage data. Like the
# Sparkle key, local builds skip the committed file, so development builds
# don't report into the real project; TELEMETRY_DEV=1 opts back in.
if [ -f Resources/telemetry.json ] && { [ "$BUILD_NUMBER" != 1 ] || [ -n "${TELEMETRY_DEV:-}" ]; }; then
    POSTHOG_API_KEY="$(plutil -extract apiKey raw -o - Resources/telemetry.json 2>/dev/null || true)"
    POSTHOG_HOST="$(plutil -extract host raw -o - Resources/telemetry.json 2>/dev/null || true)"
fi
POSTHOG_API_KEY=${POSTHOG_API_KEY:-}
POSTHOG_HOST=${POSTHOG_HOST:-https://us.i.posthog.com}
# Both go into Info.plist as they are, so only plain values get through.
if [ -n "$POSTHOG_API_KEY" ]; then
    if ! printf '%s' "$POSTHOG_API_KEY" | grep -Eq '^phc_[A-Za-z0-9_-]{8,100}$'; then
        echo "error: POSTHOG_API_KEY isn't a PostHog project key (phc_…)" >&2
        exit 1
    fi
    if ! printf '%s' "$POSTHOG_HOST" | grep -Eq '^https://[A-Za-z0-9.-]+(:[0-9]+)?/?$|^http://(127\.0\.0\.1|localhost)(:[0-9]+)?/?$'; then
        echo "error: POSTHOG_HOST must be an https:// host, like https://eu.i.posthog.com" >&2
        exit 1
    fi
fi

# The engine the app links, first. A release build is for both kinds of Mac.
ARCHS="arm64 x86_64" ./scripts/build-rust.sh

# Builds both products: the app and its widget extension. The Shortcuts
# actions need SwiftPM's Swift Build backend (the default in Xcode 27's
# Swift 6.4, which has no other): it keeps the compiler's const values and
# the linker's dependency info, which the App Intents step below reads.
# SwiftPMs that still offer a choice are asked for Swift Build.
BUILD_FLAGS="-c release"
if swift build --help-hidden 2>/dev/null | grep -q -- "--build-system"; then
    BUILD_FLAGS="$BUILD_FLAGS --build-system swiftbuild"
fi
swift build $BUILD_FLAGS
BIN="$(swift build $BUILD_FLAGS --show-bin-path)"
APP=Ballast.app
WIDGET="$APP/Contents/PlugIns/BallastWidget.appex"
SPARKLE="$APP/Contents/Frameworks/Sparkle.framework"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$APP/Contents/Frameworks" "$WIDGET/Contents/MacOS"
cp "$BIN/Ballast" "$APP/Contents/MacOS/Ballast"
cp "$BIN/BallastWidget" "$WIDGET/Contents/MacOS/BallastWidget"

# Sparkle, for in-app updates. ditto keeps the framework's Versions/Current
# symlinks, which its signature covers. Its XPC services are only for
# sandboxed apps; Ballast isn't one, and Sparkle's docs say they can go.
# Headers and modules are for compiling against it, and Xcode strips them
# when it embeds a framework too.
ditto "$BIN/Sparkle.framework" "$SPARKLE"
for part in XPCServices Headers PrivateHeaders Modules; do
    rm -rf "$SPARKLE/Versions/B/$part" "$SPARKLE/$part"
done
if ! otool -l "$APP/Contents/MacOS/Ballast" | grep -q "path @executable_path/../Frameworks "; then
    echo "error: Ballast's binary has no @executable_path/../Frameworks rpath; it can't load Sparkle." >&2
    exit 1
fi
# The icon is rendered from SwiftUI by scripts/make-icon.swift.
[ -f Resources/AppIcon.icns ] || swift scripts/make-icon.swift
cp Resources/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"

# Shortcuts, Siri and Spotlight find the app's actions through
# Contents/Resources/Metadata.appintents, which Xcode writes with
# appintentsmetadataprocessor after linking. SwiftPM doesn't run it, so this
# does, with the arguments Xcode 27 passes: the Ballast module's source list
# and .swiftconstvalues, and the linker's dependency info (how it knows the
# binary links AppIntents; without it, extraction is skipped). Without the
# metadata the actions silently never appear, so a missing one is loud: a
# warning (older toolchains, e.g. CI runners before Xcode 27), or a failure
# with REQUIRE_APP_INTENTS=1.
intents_missing() {
    if [ -n "${REQUIRE_APP_INTENTS:-}" ]; then
        echo "error: $1" >&2
        exit 1
    fi
    echo "warning: $1; this build has no Shortcuts actions" >&2
    [ -n "${GITHUB_ACTIONS:-}" ] && echo "::warning title=No Shortcuts actions::$1"
    rm -rf "$APP/Contents/Resources/Metadata.appintents"
    INTENTS_OK=
}
INTENTS_OK=1
ARCH="$(uname -m)"
OBJECTS="$(find .build/out/Intermediates.noindex -type f -name Ballast.SwiftFileList -path "*/Release/*/Objects-normal/$ARCH/*" 2>/dev/null | head -n 1)"
OBJECTS="${OBJECTS%/*}"
INTENTS="$(pwd)/.build/appintents"
rm -rf "$INTENTS" && mkdir -p "$INTENTS"
[ -n "$OBJECTS" ] && find "$(pwd)/$OBJECTS" -maxdepth 1 -name "*.swiftconstvalues" > "$INTENTS/const-values.list"
if [ -z "$OBJECTS" ] || [ ! -s "$INTENTS/const-values.list" ] || [ ! -f "$OBJECTS/Ballast_dependency_info.dat" ]; then
    intents_missing "no const values or link dependency info under .build/out (App Intents metadata needs SwiftPM's Swift Build backend, Xcode 27)"
fi
if [ -n "$INTENTS_OK" ]; then
: > "$INTENTS/no-dependencies.list"
TOOLCHAIN="$(xcrun --find swiftc)" && TOOLCHAIN="${TOOLCHAIN%/usr/bin/swiftc}"
# Its log goes to a file: it notes every step, and skipping extraction is
# only a warning, which the check below turns into a failure.
xcrun appintentsmetadataprocessor \
    --toolchain-dir "$TOOLCHAIN" \
    --module-name Ballast \
    --sdk-root "$(xcrun --sdk macosx --show-sdk-path)" \
    --xcode-version "$(xcodebuild -version | awk '/Build version/ { print $3 }')" \
    --platform-family macOS \
    --deployment-target 26.0 \
    --bundle-identifier "$BUNDLE_ID" \
    --output "$(pwd)/$APP/Contents/Resources" \
    --target-triple "$ARCH-apple-macos26.0" \
    --binary-file "$(pwd)/$APP/Contents/MacOS/Ballast" \
    --dependency-file "$OBJECTS/Ballast_dependency_info.dat" \
    --stringsdata-file "$INTENTS/ExtractedAppShortcutsMetadata.stringsdata" \
    --source-file-list "$OBJECTS/Ballast.SwiftFileList" \
    --metadata-file-list "$INTENTS/no-dependencies.list" \
    --static-metadata-file-list "$INTENTS/no-dependencies.list" \
    --swift-const-vals-list "$INTENTS/const-values.list" \
    --compile-time-extraction \
    --deployment-aware-processing \
    --no-app-shortcuts-localization > "$INTENTS/extract.log" 2>&1 || cat "$INTENTS/extract.log" >&2
if [ ! -f "$APP/Contents/Resources/Metadata.appintents/extract.actionsdata" ] || grep -q -E "error:|skipped" "$INTENTS/extract.log"; then
    cat "$INTENTS/extract.log" >&2
    intents_missing "App Intents metadata wasn't extracted"
else
    grep "warning:" "$INTENTS/extract.log" >&2 || true
fi
fi

# ballast://overview and ballast://cleanup open those screens (the widget
# links to them). SUEnableAutomaticChecks stays unset: Sparkle asks on the
# second launch whether to check, and nothing goes online before that.
if [ -n "$SPARKLE_PUBLIC_KEY" ]; then
    SPARKLE_KEY_ENTRY="<key>SUPublicEDKey</key><string>${SPARKLE_PUBLIC_KEY}</string>"
else
    SPARKLE_KEY_ENTRY=""
    echo "note: no Sparkle public key (Resources/sparkle-public-key.txt or SPARKLE_PUBLIC_KEY); this build won't check for updates"
fi
if [ -n "$POSTHOG_API_KEY" ]; then
    TELEMETRY_ENTRY="<key>BallastTelemetryKey</key><string>${POSTHOG_API_KEY}</string><key>BallastTelemetryHost</key><string>${POSTHOG_HOST}</string>"
else
    TELEMETRY_ENTRY=""
    echo "note: no PostHog key (Resources/telemetry.json or POSTHOG_API_KEY); this build can't share usage data"
fi
cat > "$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Ballast</string>
    <key>CFBundleIdentifier</key><string>${BUNDLE_ID}</string>
    <key>CFBundleExecutable</key><string>Ballast</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>${VERSION}</string>
    <key>CFBundleVersion</key><string>${BUILD_NUMBER}</string>
    <key>CFBundleIconFile</key><string>AppIcon</string>
    <key>LSMinimumSystemVersion</key><string>26.0</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>SUFeedURL</key><string>${SPARKLE_FEED_URL}</string>
    ${SPARKLE_KEY_ENTRY}
    <key>SUScheduledCheckInterval</key><integer>86400</integer>
    ${TELEMETRY_ENTRY}
    <key>CFBundleURLTypes</key>
    <array>
        <dict>
            <key>CFBundleURLName</key><string>${BUNDLE_ID}</string>
            <key>CFBundleURLSchemes</key><array><string>ballast</string></array>
        </dict>
    </array>
</dict>
</plist>
EOF

# An app extension: an XPC!-type bundle that WidgetKit finds through the
# containing app. Its versions have to match the app's.
cat > "$WIDGET/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>BallastWidget</string>
    <key>CFBundleDisplayName</key><string>Ballast</string>
    <key>CFBundleIdentifier</key><string>${BUNDLE_ID}.widget</string>
    <key>CFBundleExecutable</key><string>BallastWidget</string>
    <key>CFBundlePackageType</key><string>XPC!</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>CFBundleShortVersionString</key><string>${VERSION}</string>
    <key>CFBundleVersion</key><string>${BUILD_NUMBER}</string>
    <key>CFBundleSupportedPlatforms</key><array><string>MacOSX</string></array>
    <key>LSMinimumSystemVersion</key><string>26.0</string>
    <key>NSExtension</key>
    <dict>
        <key>NSExtensionPointIdentifier</key><string>com.apple.widgetkit-extension</string>
    </dict>
</dict>
</plist>
EOF

# Sign with a real identity when one is available: it keeps Full Disk Access
# and other macOS privacy grants across rebuilds and Sparkle updates (ad-hoc
# signatures change their CDHash on every build, and macOS silently drops
# every TCC grant). Put `SIGN_ID=<identity hash or name>` in
# scripts/signing.local (gitignored) or the environment; otherwise auto-pick
# Developer ID Application (preferred, matches GitHub releases) or Apple
# Development from the keychain before falling back to ad-hoc.
[ -f scripts/signing.local ] && . scripts/signing.local
IDENTITIES="$(security find-identity -v -p codesigning 2>/dev/null || true)"
IDENTITY=""
if [ -n "${SIGN_ID:-}" ] && printf '%s\n' "$IDENTITIES" | grep -q "$SIGN_ID"; then
    IDENTITY="$SIGN_ID"
else
    [ -n "${SIGN_ID:-}" ] && echo "warning: configured SIGN_ID ($SIGN_ID) not found in keychain; checking available identities" >&2
    if [ "${SIGN_ID:-}" != "-" ]; then
        IDENTITY="$(printf '%s\n' "$IDENTITIES" | grep "Developer ID Application" | head -n 1 | awk '{print $2}')"
        if [ -z "$IDENTITY" ]; then
            IDENTITY="$(printf '%s\n' "$IDENTITIES" | grep "Apple Development" | head -n 1 | awk '{print $2}')"
        fi
    fi
fi
if [ -z "$IDENTITY" ]; then
    echo "warning: signing ad-hoc; macOS will drop Full Disk Access and other permissions after each rebuild/update" >&2
    IDENTITY=-
    SIGN_FLAGS=""
    SPARKLE_FLAGS="--options runtime"
elif printf '%s\n' "$IDENTITIES" | grep "$IDENTITY" | grep -q "Developer ID Application"; then
    echo "Signing with Developer ID Application ($IDENTITY)"
    if [ -n "${GITHUB_ACTIONS:-}" ] || [ -n "${SIGN_TIMESTAMP:-}" ]; then
        SIGN_FLAGS="--options runtime --timestamp"
        SPARKLE_FLAGS="--options runtime --timestamp"
    else
        SIGN_FLAGS="--options runtime"
        SPARKLE_FLAGS="--options runtime"
    fi
else
    echo "Signing with development identity ($IDENTITY)"
    SIGN_FLAGS="--options runtime"
    SPARKLE_FLAGS="--options runtime"
fi
# Inside out, never --deep: Sparkle's helpers and then the framework (in the
# order Sparkle's docs give), the widget with its sandbox entitlements, then
# the app (which has none) around them.
codesign --force $SPARKLE_FLAGS --sign "$IDENTITY" "$SPARKLE/Versions/B/Autoupdate"
codesign --force $SPARKLE_FLAGS --sign "$IDENTITY" "$SPARKLE/Versions/B/Updater.app"
codesign --force $SPARKLE_FLAGS --sign "$IDENTITY" "$SPARKLE"
codesign --force $SIGN_FLAGS --sign "$IDENTITY" --entitlements Resources/BallastWidget.entitlements "$WIDGET"
codesign --force $SIGN_FLAGS --sign "$IDENTITY" "$APP"
if [ "$IDENTITY" != "-" ]; then
    codesign --verify --strict --verbose=2 "$APP"
fi
echo "Built $APP"
