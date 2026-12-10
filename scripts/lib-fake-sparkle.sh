#!/usr/bin/env bash
# Test helper, sourced by the script tests that build a fake Tadpole.app (test-make-app-bundle.sh, test-verify-release.sh).
# A stand-in for Sparkle.framework, shaped like the real one (Versions/B, links at the top, the updater tools, headers and
# XPC services) but holding stub programs, so no Sparkle download and no network are needed. SwiftPM puts the real one next
# to the app binary, which is where scripts/make-app-bundle.sh looks.
#
#   fake_framework <folder the binary sits in> <a stub executable to copy>
fake_framework() {
    local fw="$1/Sparkle.framework" stub="$2" v n
    v="$fw/Versions/B"
    mkdir -p "$v/Resources" "$v/Headers" "$v/Updater.app/Contents/MacOS" "$v/XPCServices/Installer.xpc/Contents/MacOS"
    cp "$stub" "$v/Sparkle"; cp "$stub" "$v/Autoupdate"
    cp "$stub" "$v/Updater.app/Contents/MacOS/Updater"; cp "$stub" "$v/XPCServices/Installer.xpc/Contents/MacOS/Installer"
    echo "// header" > "$v/Headers/Sparkle.h"
    printf '<?xml version="1.0" encoding="UTF-8"?>\n<plist version="1.0"><dict><key>CFBundleIdentifier</key><string>org.sparkle-project.Sparkle</string><key>CFBundleExecutable</key><string>Sparkle</string><key>CFBundlePackageType</key><string>FMWK</string></dict></plist>\n' > "$v/Resources/Info.plist"
    printf '<?xml version="1.0" encoding="UTF-8"?>\n<plist version="1.0"><dict><key>CFBundleIdentifier</key><string>org.sparkle-project.Sparkle.Updater</string><key>CFBundleExecutable</key><string>Updater</string><key>CFBundlePackageType</key><string>APPL</string></dict></plist>\n' > "$v/Updater.app/Contents/Info.plist"
    printf '<?xml version="1.0" encoding="UTF-8"?>\n<plist version="1.0"><dict><key>CFBundleIdentifier</key><string>org.sparkle-project.InstallerLauncher</string><key>CFBundleExecutable</key><string>Installer</string><key>CFBundlePackageType</key><string>XPC!</string></dict></plist>\n' > "$v/XPCServices/Installer.xpc/Contents/Info.plist"
    ln -s B "$fw/Versions/Current"
    for n in Sparkle Autoupdate Resources Headers Updater.app XPCServices; do ln -s "Versions/Current/$n" "$fw/$n"; done
}

# fake_public_key: a made-up PUBLIC key (32 bytes in base64) that passes the shape check. It belongs to no one.
fake_public_key() { printf 'tadpole-test-public-key-32bytes!' | base64; }
