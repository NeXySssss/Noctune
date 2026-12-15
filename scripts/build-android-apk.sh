#!/usr/bin/env bash
# Pure-Rust Makepad Android APK builder with Android Auto MediaBrowserService injection.
# ZERO Gradle, ZERO Kotlin, ZERO AndroidX — uses cargo-makepad + javac + d8 + zipalign + apksigner directly.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export PATH="$HOME/.cargo/bin:$PATH"
cd "$ROOT_DIR"

ABI="${1:-aarch64,x86_64}"
OUT_APK="${2:-$ROOT_DIR/dist/ym-native-android.apk}"
mkdir -p "$(dirname "$OUT_APK")"

echo "==> [1/4] Building Makepad Rust APK for $ABI (no Gradle, no JVM UI)..."
# cargo-makepad injects `-Z allow-features=` with `rustup run stable`, expecting RUSTC_BOOTSTRAP=1
export RUSTC_BOOTSTRAP=1
cargo makepad android \
  --abi="$ABI" \
  --package-name="ru.nexys.ymrust" \
  --app-label="ym_rust" \
  --no-icon \
  build \
  -p ym-mobile \
  --release

APK_DIR="$ROOT_DIR/target/makepad-android-apk/ym_mobile/apk"
RAW_APK="$(find "$APK_DIR" -maxdepth 1 -name '*.apk' ! -name '*.unaligned.apk' | head -n 1)"
if [[ -z "$RAW_APK" || ! -f "$RAW_APK" ]]; then
  echo "ERROR: Could not find built APK under $APK_DIR" >&2
  exit 1
fi
echo "==> Base Makepad APK: $RAW_APK"

# Locate cargo-makepad's bundled Android SDK (installed by `cargo makepad android install-toolchain`)
SDK_DIR="${MAKEPAD_ANDROID_SDK_DIR:-}"
if [[ -z "$SDK_DIR" ]]; then
  for cand in \
    "$HOME/.cargo/makepad-android-sdk" \
    "$HOME/.makepad/android-sdk" \
    "$HOME/.local/share/cargo-makepad/android-sdk" \
    "$ROOT_DIR/target/makepad-android-sdk"; do
    if [[ -d "$cand/platforms" ]]; then
      SDK_DIR="$cand"
      break
    fi
  done
fi
if [[ -z "$SDK_DIR" ]]; then
  # Discover dynamically where cargo-makepad placed android.jar
  FOUND_JAR="$(find "$HOME" /root /tmp -maxdepth 6 -name 'android.jar' 2>/dev/null | head -n 1 || true)"
  if [[ -n "$FOUND_JAR" ]]; then
    SDK_DIR="$(dirname "$(dirname "$(dirname "$FOUND_JAR")")")"
  fi
fi
if [[ -z "$SDK_DIR" || ! -d "$SDK_DIR" ]]; then
  echo "ERROR: Android SDK directory not found; set MAKEPAD_ANDROID_SDK_DIR" >&2
  exit 1
fi

ANDROID_JAR="$(find "$SDK_DIR/platforms" -name 'android.jar' | sort -V | tail -n 1)"
BUILD_TOOLS="$(find "$SDK_DIR/build-tools" -mindepth 1 -maxdepth 1 -type d | sort -V | tail -n 1)"
D8_JAR="$BUILD_TOOLS/lib/d8.jar"
ZIPALIGN="$BUILD_TOOLS/zipalign"
APKSIGNER="$BUILD_TOOLS/apksigner"
JAVA_HOME_BIN="${SDK_DIR}/openjdk/bin"
if [[ -x "$JAVA_HOME_BIN/javac" ]]; then
  JAVAC="$JAVA_HOME_BIN/javac"
  JAVA="$JAVA_HOME_BIN/java"
  KEYTOOL="$JAVA_HOME_BIN/keytool"
else
  JAVAC="$(command -v javac)"
  JAVA="$(command -v java)"
  KEYTOOL="$(command -v keytool)"
fi

echo "==> [2/4] Compiling pure-SDK YmAutoMediaService.java (Android Auto bridge)..."
WORK_DIR="$ROOT_DIR/target/makepad-android-apk/ym_mobile/auto-merge"
rm -rf "$WORK_DIR"
mkdir -p "$WORK_DIR/classes" "$WORK_DIR/dex" "$WORK_DIR/apk"

"$JAVAC" \
  -encoding UTF-8 \
  -source 1.8 -target 1.8 \
  -classpath "$ANDROID_JAR" \
  -d "$WORK_DIR/classes" \
  "$ROOT_DIR/crates/ym-mobile/resources/android/java/ru/nexys/ymrust/YmAutoMediaService.java"

echo "==> [3/4] Merging YmAutoMediaService into classes.dex via d8..."
unzip -q -o "$RAW_APK" classes.dex -d "$WORK_DIR/apk"
CLASS_FILES=()
while IFS= read -r -d '' f; do
  CLASS_FILES+=("$f")
done < <(find "$WORK_DIR/classes" -name '*.class' -print0)

"$JAVA" -cp "$D8_JAR" com.android.tools.r8.D8 \
  --min-api 28 \
  --classpath "$ANDROID_JAR" \
  --output "$WORK_DIR/dex" \
  "$WORK_DIR/apk/classes.dex" \
  "${CLASS_FILES[@]}"

echo "==> [4/4] Repacking, zipaligning, and signing APK..."
cp "$RAW_APK" "$WORK_DIR/repacked.apk"
# Remove old signature entries before updating classes.dex
zip -q -d "$WORK_DIR/repacked.apk" "META-INF/*" || true
(cd "$WORK_DIR/dex" && zip -q -u "$WORK_DIR/repacked.apk" classes.dex)

"$ZIPALIGN" -p -f 4 "$WORK_DIR/repacked.apk" "$WORK_DIR/aligned.apk"

KEYSTORE="$WORK_DIR/ym-rust-release.keystore"
if [[ -n "${ANDROID_KEYSTORE_PATH:-}" && -f "$ANDROID_KEYSTORE_PATH" ]]; then
  KEYSTORE="$ANDROID_KEYSTORE_PATH"
  KS_PASS="${ANDROID_KEYSTORE_PASS:-android}"
  KS_ALIAS="${ANDROID_KEY_ALIAS:-ymrust}"
else
  KS_PASS="android"
  KS_ALIAS="ymrust"
  "$KEYTOOL" -genkeypair -v \
    -keystore "$KEYSTORE" \
    -storepass "$KS_PASS" \
    -keypass "$KS_PASS" \
    -alias "$KS_ALIAS" \
    -keyalg RSA -keysize 2048 -validity 10000 \
    -dname "CN=YM-Rust,O=NeXySssss,C=RU" >/dev/null 2>&1
fi

"$APKSIGNER" sign \
  --ks "$KEYSTORE" \
  --ks-pass "pass:$KS_PASS" \
  --key-pass "pass:$KS_PASS" \
  --ks-key-alias "$KS_ALIAS" \
  --out "$OUT_APK" \
  "$WORK_DIR/aligned.apk"

"$APKSIGNER" verify --verbose "$OUT_APK"
ls -lh "$OUT_APK"
echo "==> Done! Signed APK with Android Auto support: $OUT_APK"
