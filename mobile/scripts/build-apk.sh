#!/bin/bash
# Builds mobile/dist/zeno.apk, signed with the owner's own key. Extra arguments go to Gradle.
# The first run creates the key; its random password lives in the login Keychain only. Keep the key file: without it
# a new build cannot replace the installed app, the phone has to uninstall and pair again.
set -euo pipefail
cd "$(dirname "$0")/.."
# Not the shell's JAVA_HOME: that may be a Java too old for Gradle.
JAVA_HOME="${ZENO_JDK:-$HOME/Library/Android/jdk-17/Contents/Home}"
ANDROID_HOME="${ANDROID_HOME:-$HOME/Library/Android/sdk}"
export JAVA_HOME ANDROID_HOME
key="$HOME/Library/Application Support/zeno-mobile/release.p12"
service=zeno-mobile-signing

pnpm install --frozen-lockfile
# Always from scratch: android/ is generated, and leftovers could hide a change in app.json.
pnpm exec expo prebuild --platform android --clean --no-install
(cd android && "${GRADLE:-./gradlew}" --console=plain :app:assembleRelease "$@")

if [ ! -f "$key" ]; then
  mkdir -p "$(dirname "$key")" && chmod 700 "$(dirname "$key")"
  KEY_PASS=$(openssl rand -hex 24)
  export KEY_PASS
  # Over stdin: arguments are visible to other processes.
  printf 'add-generic-password -U -a zeno -s %s -w %s\n' "$service" "$KEY_PASS" | security -i
  "$JAVA_HOME/bin/keytool" -genkeypair -keystore "$key" -storetype PKCS12 -alias zeno -keyalg RSA -keysize 4096 \
    -validity 10950 -dname "CN=Zeno mobile (own build)" -storepass:env KEY_PASS
  chmod 600 "$key"
fi
KEY_PASS=$(security find-generic-password -a zeno -s "$service" -w)
export KEY_PASS

# Gradle signs with the public debug key of the template; this replaces that signature.
signer=$(find "$ANDROID_HOME/build-tools" -name apksigner | sort -V | tail -1)
mkdir -p dist
"$signer" sign --ks "$key" --ks-key-alias zeno --ks-pass env:KEY_PASS --v4-signing-enabled false \
  --out dist/zeno.apk android/app/build/outputs/apk/release/app-release.apk
"$signer" verify --min-sdk-version 33 --print-certs dist/zeno.apk | grep -v 'public key'
ls -lh dist/zeno.apk
