#!/bin/sh
# Makes Skipper's signing keys, on a Mac: release/make-keys.sh NEW-FOLDER
#
# This is needed once. An installed app only accepts updates signed with the key it
# knows, so new keys mean that everyone has to install Skipper by hand again.
#
#   public-key.txt            goes into this folder in the repository. Not a secret.
#   update-key.txt            signs updates
#   certificate.p12           signs the app, so that macOS recognises it from version
#   certificate-password.txt  to version
set -eu
umask 077
folder=$1
mkdir "$folder"
cd "$folder"

cat >make-key.swift <<'SWIFT'
import CryptoKit
import Foundation

let key = Curve25519.Signing.PrivateKey()
func save(_ data: Data, _ name: String) throws {
    try Data((data.base64EncodedString() + "\n").utf8).write(to: URL(filePath: name))
}
try save(key.rawRepresentation, "update-key.txt")
try save(key.publicKey.rawRepresentation, "public-key.txt")
SWIFT
swift make-key.swift
rm make-key.swift

cat >certificate.cnf <<'CONFIG'
[req]
distinguished_name = name
x509_extensions = extensions
prompt = no
[name]
CN = Skipper
[extensions]
basicConstraints = critical, CA:false
keyUsage = critical, digitalSignature
extendedKeyUsage = critical, codeSigning
CONFIG
# The one that comes with macOS writes files that macOS can read.
openssl=/usr/bin/openssl
$openssl req -x509 -newkey rsa:3072 -sha256 -days 7300 -nodes -config certificate.cnf \
    -keyout certificate-key.pem -out certificate.pem 2>/dev/null
$openssl rand -hex 24 >certificate-password.txt
$openssl pkcs12 -export -name Skipper -inkey certificate-key.pem -in certificate.pem \
    -passout file:certificate-password.txt -out certificate.p12
rm certificate.cnf certificate-key.pem certificate.pem
chmod 600 ./*
