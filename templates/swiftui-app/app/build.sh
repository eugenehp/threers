#!/bin/zsh
# Builds this crate as a SwiftUI app with no Xcode project (the Rust library
# with cargo, the app with swiftc, an Info.plist and a signature) and runs it.
#
#   app/build.sh                   this Mac
#   app/build.sh ios               the iPhone simulator
#   app/build.sh vision            the Apple Vision Pro simulator
#   app/build.sh ios-device        } SIGN_IDENTITY="Apple Development: …"
#   app/build.sh vision-device     } and PROFILE=path/to.mobileprovision
#
# Settings (environment): APP_NAME (default the package name), BUNDLE_ID
# (default com.example.<package>), SIM (a simulator's UDID; default the first
# of its kind), RUN=0 to build only, CONSOLE=file for the app's output,
# SHOT=secs:file.png for a simulator's screenshot that long after launch,
# CARGO_TARGET_DIR.
set -eu
here=${0:A:h}
crate=${here:h}
kind=${1:-mac}
package=$(sed -n 's/^name *= *"\(.*\)"/\1/p' "$crate/Cargo.toml" | head -1)
version=$(sed -n 's/^version *= *"\(.*\)"/\1/p' "$crate/Cargo.toml" | head -1)
lib=${package//-/_}
bundle_id=${BUNDLE_ID:-com.example.$package}
target_dir=${CARGO_TARGET_DIR:-$crate/target}

case $kind in
  mac)           rust=aarch64-apple-darwin       swift=arm64-apple-macos14.0          sdk=macosx          platform=MacOSX min=14.0 ;;
  ios)           rust=aarch64-apple-ios-sim      swift=arm64-apple-ios17.0-simulator  sdk=iphonesimulator platform=iPhoneSimulator min=17.0 family='[1,2]' device=iPhone ;;
  ios-device)    rust=aarch64-apple-ios          swift=arm64-apple-ios17.0            sdk=iphoneos        platform=iPhoneOS min=17.0 family='[1,2]' ;;
  vision)        rust=aarch64-apple-visionos-sim swift=arm64-apple-xros2.0-simulator  sdk=xrsimulator     platform=XRSimulator min=2.0 family='[7]' device='Apple Vision Pro' ;;
  vision-device) rust=aarch64-apple-visionos     swift=arm64-apple-xros2.0            sdk=xros            platform=XROS min=2.0 family='[7]' ;;
  *) echo "usage: app/build.sh [mac|ios|ios-device|vision|vision-device]"; exit 1 ;;
esac

# Only this platform's: C libraries refuse two.
unset MACOSX_DEPLOYMENT_TARGET IPHONEOS_DEPLOYMENT_TARGET XROS_DEPLOYMENT_TARGET
case $kind in
  mac)  export MACOSX_DEPLOYMENT_TARGET=$min frameworks=(-framework AppKit) ;;
  ios*) export IPHONEOS_DEPLOYMENT_TARGET=$min frameworks=(-framework UIKit) ;;
  *)    export XROS_DEPLOYMENT_TARGET=$min frameworks=(-framework UIKit) ;;
esac

echo "==> $package for $rust"
CARGO_TARGET_DIR=$target_dir cargo build --manifest-path "$crate/Cargo.toml" --lib --target $rust --release
# `ThreersWindow`, the view, comes with the threers-window crate.
window=$(cargo metadata --manifest-path "$crate/Cargo.toml" --format-version 1 |
  grep -o '"manifest_path":"[^"]*threers-window[^"/]*/Cargo.toml"' | head -1 | sed -E 's/.*:"(.*)\/Cargo.toml"/\1/')

app=$target_dir/swiftui-app/$kind/$package.app
rm -rf "$app"
if [[ $kind == mac ]]; then bin=$app/Contents/MacOS plist=$app/Contents/Info.plist; else bin=$app plist=$app/Info.plist; fi
mkdir -p "$bin"
xcrun --sdk $sdk swiftc -O -parse-as-library -target $swift \
  "$here"/*.swift "$window/swift/ThreersWindow.swift" "$target_dir/$rust/release/lib$lib.a" \
  $frameworks -framework SwiftUI -framework Metal -framework QuartzCore -framework CoreGraphics \
  -framework CoreFoundation -framework Foundation -lobjc -liconv -Xlinker -dead_strip -o "$bin/$package"

plutil -create xml1 "$plist"
set_key() { plutil -replace "$1" "$2" "$3" "$plist"; }
set_key CFBundleExecutable -string "$package"
set_key CFBundleName -string "${APP_NAME:-$package}"
set_key CFBundleDisplayName -string "${APP_NAME:-$package}"
set_key CFBundleIdentifier -string "$bundle_id"
set_key CFBundleShortVersionString -string "$version"
set_key CFBundleVersion -string 1
set_key CFBundlePackageType -string APPL
set_key CFBundleSupportedPlatforms -json "[\"$platform\"]"
if [[ $kind == mac ]]; then
  set_key LSMinimumSystemVersion -string $min
  set_key NSHighResolutionCapable -bool true
else
  set_key MinimumOSVersion -string $min
  set_key UIDeviceFamily -json "$family"
  set_key UILaunchScreen -json '{}'
  set_key UIApplicationSceneManifest -json '{"UIApplicationSupportsMultipleScenes": false, "UISceneConfigurations": {}}'
fi
if [[ $kind == *-device ]]; then
  [[ -n ${PROFILE:-} ]] && cp "$PROFILE" "$app/embedded.mobileprovision"
  codesign --force --sign "${SIGN_IDENTITY:?set SIGN_IDENTITY to your signing identity}" "$app"
else
  codesign --force --sign - "$app"
fi
echo "==> built $app"
[[ $kind == *-device || ${RUN:-1} != 1 ]] && exit 0

if [[ $kind == mac ]]; then
  if [[ -n ${CONSOLE:-} ]]; then "$bin/$package" > "$CONSOLE" 2>&1 & else open "$app"; fi
  exit 0
fi
sim=${SIM:-$(xcrun simctl list devices available | grep "$device" | head -1 | sed -E 's/.*\(([0-9A-F-]{36})\).*/\1/')}
[[ -z $sim ]] && { echo "no $device simulator: Xcode → Settings → Components"; exit 1; }
xcrun simctl bootstatus "$sim" -b > /dev/null
[[ -z ${SHOT:-} ]] && open -a Simulator
xcrun simctl install "$sim" "$app"
if [[ -n ${CONSOLE:-} ]]; then
  xcrun simctl launch --console-pty --terminate-running-process "$sim" "$bundle_id" > "$CONSOLE" 2>&1 &
else
  xcrun simctl launch --terminate-running-process "$sim" "$bundle_id"
fi
if [[ -n ${SHOT:-} ]]; then
  sleep "${SHOT%%:*}"
  xcrun simctl io "$sim" screenshot "${SHOT#*:}" > /dev/null
  echo "==> screenshot ${SHOT#*:}"
fi
