#!/bin/sh
# Builds build/Skipper.app, with the server in it.
#
# It is for this Mac only, unless ARCHS says otherwise, such as "arm64 x86_64".
set -eu
cd "$(dirname "$0")/.."
root=$(cd ../.. && pwd)
archs=${ARCHS:-$(uname -m)}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)
public_key=$(cat "$root/release/public-key.txt")

app=build/Skipper.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Frameworks"

parts=$(mktemp -d)
trap 'rm -rf "$parts"' EXIT
for arch in $archs; do
    target=$(echo "$arch" | sed 's/arm64/aarch64/')-apple-darwin
    # The version of Rust is pinned, and only has this Mac's own target at first.
    (cd "$root" && rustup target add "$target" &&
        cargo build --release --locked --package skipper-server --bin skipper-server \
            --target "$target")
    cp "$root/target/$target/release/skipper-server" "$parts/server-$arch"
    swift build --configuration release --product Skipper --arch "$arch"
    products=$(swift build --configuration release --arch "$arch" --show-bin-path)
    cp "$products/Skipper" "$parts/app-$arch"
done
lipo -create "$parts"/server-* -output "$app/Contents/MacOS/skipper-server"
lipo -create "$parts"/app-* -output "$app/Contents/MacOS/Skipper"

# The app has no sandbox, so it does not need Sparkle's services for that.
ditto "$products/Sparkle.framework" "$app/Contents/Frameworks/Sparkle.framework"
rm -rf "$app/Contents/Frameworks/Sparkle.framework/XPCServices" \
    "$app/Contents/Frameworks/Sparkle.framework/Versions/B/XPCServices"

plist=$app/Contents/Info.plist
cp Info.plist "$plist"
plutil -insert CFBundleShortVersionString -string "$version" "$plist"
plutil -insert CFBundleVersion -string "$version" "$plist"
plutil -insert SUPublicEDKey -string "$public_key" "$plist"

# An ad-hoc signature is free, and Apple silicon does not run apps without one.
scripts/sign-app.sh "$app" -
echo "Built $PWD/$app"
