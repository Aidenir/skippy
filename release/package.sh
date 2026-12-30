#!/bin/sh
# Signs a release and writes what installed versions look for, on a Mac:
#
#   release/package.sh Skipper.app SERVERS-FOLDER OUTPUT-FOLDER NOTES.md
#
# SERVERS-FOLDER has one server for each Linux target, named skipper-server-TARGET.
# It takes the keys from make-keys.sh as UPDATE_KEY, CERTIFICATE (in base64) and
# CERTIFICATE_PASSWORD. SIGN_UPDATE is the path to Sparkle's sign_update.
set -eu
umask 077
app=$1
servers=$2
output=$3
notes=$4
scripts=$(cd "$(dirname "$0")/../apps/mac/scripts" && pwd)
address=${RELEASES:-https://github.com/Aidenir/skippy/releases}
version=$(plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist")
mkdir -p "$output"

secrets=$(mktemp -d)
keychain=$secrets/skipper.keychain-db
old_keychains=$(security list-keychains -d user | tr -d '"')
clean_up() {
    # shellcheck disable=SC2086 # One argument for each keychain.
    security list-keychains -d user -s $old_keychains
    security delete-keychain "$keychain" || true
    rm -rf "$secrets"
}
trap clean_up EXIT

# The certificate, in a keychain that only lives as long as this script.
echo "$CERTIFICATE" | base64 --decode >"$secrets/certificate.p12"
password=$(openssl rand -hex 24)
security create-keychain -p "$password" "$keychain"
security unlock-keychain -p "$password" "$keychain"
security import "$secrets/certificate.p12" -k "$keychain" -P "$CERTIFICATE_PASSWORD" \
    -T /usr/bin/codesign >/dev/null
security set-key-partition-list -S apple-tool:,apple: -s -k "$password" "$keychain" >/dev/null
# shellcheck disable=SC2086
security list-keychains -d user -s "$keychain" $old_keychains
# By its fingerprint, because macOS does not trust the certificate and hides its name.
identity=$(security find-identity -p codesigning "$keychain" | awk '/"Skipper"/ {print $2; exit}')
"$scripts/sign-app.sh" "$app" "$identity"

signature() {
    echo "$UPDATE_KEY" | "$SIGN_UPDATE" --ed-key-file - -p "$1"
}

# The app.
archive=Skipper-$version.zip
ditto -c -k --sequesterRsrc --keepParent "$app" "$output/$archive"
cat >"$output/appcast.xml" <<XML
<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0" xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle">
  <channel>
    <title>Skipper</title>
    <item>
      <title>$version</title>
      <pubDate>$(LC_ALL=C date -u '+%a, %d %b %Y %H:%M:%S +0000')</pubDate>
      <sparkle:version>$version</sparkle:version>
      <sparkle:minimumSystemVersion>$(plutil -extract LSMinimumSystemVersion raw "$app/Contents/Info.plist")</sparkle:minimumSystemVersion>
      <description sparkle:format="markdown"><![CDATA[
$(sed 's/]]>/]] >/g' "$notes")
]]></description>
      <enclosure url="$address/download/v$version/$archive"
        length="$(stat -f %z "$output/$archive")" type="application/octet-stream"
        sparkle:edSignature="$(signature "$output/$archive")"/>
    </item>
  </channel>
</rss>
XML
echo "$UPDATE_KEY" | "$SIGN_UPDATE" --ed-key-file - "$output/appcast.xml" >/dev/null

# The servers. Their list has the version too, so that nobody can pass off an old one.
programs=
for server in "$servers"/skipper-server-*; do
    file=$(basename "$server")
    cp "$server" "$output/$file"
    hash=$(shasum -a 256 "$server" | cut -d ' ' -f 1)
    programs="$programs${programs:+,}
    \"${file#skipper-server-}\": {\"file\": \"$file\", \"sha256\": \"$hash\"}"
done
printf '{\n  "version": "%s",\n  "programs": {%s\n  }\n}\n' "$version" "$programs" \
    >"$output/server.json"
signature "$output/server.json" >"$output/server.json.sig"
sed "s|@PUBLIC_KEY@|$(cat "$scripts/../../../release/public-key.txt")|" \
    "$scripts/../../../release/install-linux.sh" >"$output/install-linux.sh"
chmod 644 "$output"/*
