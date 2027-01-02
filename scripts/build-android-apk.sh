#!/usr/bin/env bash
# Pure-Rust Makepad Android APK builder with Android Auto MediaBrowserService injection.
# ZERO Gradle, ZERO Kotlin, ZERO AndroidX — uses cargo-makepad + javac + d8 + zipalign + apksigner directly.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export PATH="$HOME/.cargo/bin:$PATH"
cd "$ROOT_DIR"

ABI="${1:-aarch64,x86_64}"
OUT_APK="${2:-$ROOT_DIR/dist/noctune-android.apk}"
mkdir -p "$(dirname "$OUT_APK")"

# Locate cargo-makepad's bundled Android SDK (installed by `cargo makepad android install-toolchain`)
SDK_DIR="${MAKEPAD_ANDROID_SDK_DIR:-}"
if [[ -z "$SDK_DIR" ]]; then
  for cand in \
    "$HOME/.makepad"/android_* \
    "$HOME/.cargo/makepad-android-sdk" \
    "$HOME/.makepad/android-sdk" \
    "$HOME/Android/Sdk" \
    "$ROOT_DIR/target/makepad-android-sdk"; do
    if [[ -d "$cand/platforms" && -d "$cand/build-tools" ]]; then
      SDK_DIR="$cand"
      break
    fi
  done
fi
if [[ -z "$SDK_DIR" || ! -d "$SDK_DIR" ]]; then
  echo "ERROR: Android SDK directory not found; set MAKEPAD_ANDROID_SDK_DIR" >&2
  exit 1
fi

# Auto-detect Android NDK clang sysroot so `rquickjs-sys` bindgen can cross-compile on Linux/macOS.
HOST_OS="$(uname -s | tr '[:upper:]' '[:lower:]')"
HOST_ARCH="$(uname -m)"
NDK_PREBUILT_CANDIDATES=()
case "${HOST_OS}-${HOST_ARCH}" in
  linux-x86_64) NDK_PREBUILT_CANDIDATES=("linux-x86_64") ;;
  linux-aarch64|linux-arm64) NDK_PREBUILT_CANDIDATES=("linux-aarch64" "linux-arm64" "linux-x86_64") ;;
  darwin-arm64|darwin-aarch64) NDK_PREBUILT_CANDIDATES=("darwin-arm64" "darwin-x86_64") ;;
  darwin-x86_64) NDK_PREBUILT_CANDIDATES=("darwin-x86_64") ;;
  *) NDK_PREBUILT_CANDIDATES=("${HOST_OS}-${HOST_ARCH}" "${HOST_OS}-*") ;;
esac

NDK_SYSROOT=""
for ndk_base in \
  "${ANDROID_NDK_HOME:-}" \
  "${ANDROID_NDK_ROOT:-}" \
  "$SDK_DIR/ndk" \
  "$HOME/.makepad"/android_*/ndk \
  "$HOME/Android/Sdk/ndk"; do
  [[ -n "$ndk_base" && -d "$ndk_base" ]] || continue
  for prebuilt in "${NDK_PREBUILT_CANDIDATES[@]}"; do
    for sysroot_cand in "$ndk_base/toolchains/llvm/prebuilt"/$prebuilt/sysroot; do
      if [[ -d "$sysroot_cand" ]]; then
        NDK_SYSROOT="$sysroot_cand"
        break 2
      fi
    done
  done
  if [[ -n "$NDK_SYSROOT" ]]; then
    break
  fi
  found="$(find "$ndk_base" -maxdepth 6 -path "*/toolchains/llvm/prebuilt/${HOST_OS}-*/sysroot" -type d 2>/dev/null | sort -V | tail -n 1 || true)"
  if [[ -n "$found" ]]; then
    NDK_SYSROOT="$found"
    break
  fi
done
if [[ -n "$NDK_SYSROOT" ]]; then
  echo "==> Using Android NDK sysroot for bindgen: $NDK_SYSROOT"
  if [[ -z "${BINDGEN_EXTRA_CLANG_ARGS_aarch64_linux_android:-}" ]]; then
    export BINDGEN_EXTRA_CLANG_ARGS_aarch64_linux_android="--target=aarch64-linux-android28 --sysroot=${NDK_SYSROOT}"
  fi
  if [[ -z "${BINDGEN_EXTRA_CLANG_ARGS_x86_64_linux_android:-}" ]]; then
    export BINDGEN_EXTRA_CLANG_ARGS_x86_64_linux_android="--target=x86_64-linux-android28 --sysroot=${NDK_SYSROOT}"
  fi
fi

echo "==> [1/4] Building Makepad Rust APK for $ABI (no Gradle, no JVM UI)..."
# cargo-makepad injects `-Z allow-features=` with `rustup run stable`, expecting RUSTC_BOOTSTRAP=1
export RUSTC_BOOTSTRAP=1
(
  cd "$ROOT_DIR/crates/noctune-mobile"
  CARGO_TARGET_DIR="$ROOT_DIR/target" cargo makepad android \
    --abi="$ABI" \
    --package-name="ru.nexys.ymrust" \
    --app-label="Noctune" \
    build \
    -p noctune-mobile \
    --release
)

APK_DIR=""
for cand in \
  "$ROOT_DIR/target/android/makepad-android-apk/noctune_mobile/apk" \
  "$ROOT_DIR/target/makepad-android-apk/noctune_mobile/apk" \
  "$ROOT_DIR/crates/noctune-mobile/target/android/makepad-android-apk/noctune_mobile/apk" \
  "$ROOT_DIR/crates/noctune-mobile/target/makepad-android-apk/noctune_mobile/apk"; do
  if [[ -d "$cand" ]]; then
    APK_DIR="$cand"
    break
  fi
done
if [[ -z "$APK_DIR" ]]; then
  echo "ERROR: Could not find makepad-android-apk output dir" >&2
  exit 1
fi
RAW_APK="$(find "$APK_DIR" -maxdepth 1 -name '*.apk' ! -name '*.unaligned.apk' | head -n 1)"
if [[ -z "$RAW_APK" || ! -f "$RAW_APK" ]]; then
  echo "ERROR: Could not find built APK under $APK_DIR" >&2
  exit 1
fi
echo "==> Base Makepad APK: $RAW_APK"

ANDROID_JAR="$(find "$SDK_DIR/platforms" -name 'android.jar' | sort -V | tail -n 1)"
BUILD_TOOLS="$(find "$SDK_DIR/build-tools" -mindepth 1 -maxdepth 1 -type d | sort -V | tail -n 1)"
if [[ -z "$ANDROID_JAR" || ! -f "$ANDROID_JAR" ]]; then
  echo "ERROR: android.jar not found under $SDK_DIR/platforms" >&2
  exit 1
fi
if [[ -z "$BUILD_TOOLS" || ! -d "$BUILD_TOOLS" ]]; then
  echo "ERROR: Android build-tools directory not found under $SDK_DIR/build-tools" >&2
  exit 1
fi
D8_JAR="$BUILD_TOOLS/lib/d8.jar"
ZIPALIGN="$BUILD_TOOLS/zipalign"
if [[ ! -f "$D8_JAR" ]]; then
  echo "ERROR: d8.jar not found at $D8_JAR" >&2
  exit 1
fi
if [[ ! -x "$ZIPALIGN" ]]; then
  echo "ERROR: zipalign not found or not executable at $ZIPALIGN" >&2
  exit 1
fi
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
for tool in "$JAVAC" "$JAVA" "$KEYTOOL"; do
  if [[ -z "$tool" || ! -x "$tool" ]]; then
    echo "ERROR: Required Java tool not found or not executable: ${tool:-<empty>}" >&2
    exit 1
  fi
done

echo "==> [2/4] Compiling pure-SDK Android Java helpers (Auto, Permissions, QR Camera)..."
WORK_DIR="$ROOT_DIR/target/makepad-android-apk/noctune_mobile/auto-merge"
rm -rf "$WORK_DIR"
mkdir -p "$WORK_DIR/classes" "$WORK_DIR/dex" "$WORK_DIR/apk"

JAVA_SOURCES=()
while IFS= read -r -d '' f; do
  JAVA_SOURCES+=("$f")
done < <(find "$ROOT_DIR/crates/noctune-mobile/resources/android/java" -name '*.java' -print0)

"$JAVAC" \
  -encoding UTF-8 \
  -source 1.8 -target 1.8 \
  -classpath "$ANDROID_JAR" \
  -d "$WORK_DIR/classes" \
  "${JAVA_SOURCES[@]}"

echo "==> [3/4] Merging YmAutoMediaService into classes.dex via d8..."
unzip -q -o "$RAW_APK" 'classes*.dex' -d "$WORK_DIR/apk"
EXISTING_DEXES=()
while IFS= read -r -d '' f; do
  EXISTING_DEXES+=("$f")
done < <(find "$WORK_DIR/apk" -maxdepth 1 -name 'classes*.dex' -print0 | sort -z -V)
if [[ ${#EXISTING_DEXES[@]} -eq 0 ]]; then
  echo "ERROR: No classes*.dex found in $RAW_APK" >&2
  exit 1
fi
CLASS_FILES=()
while IFS= read -r -d '' f; do
  CLASS_FILES+=("$f")
done < <(find "$WORK_DIR/classes" -name '*.class' -print0)

"$JAVA" -cp "$D8_JAR" com.android.tools.r8.D8 \
  --min-api 28 \
  --classpath "$ANDROID_JAR" \
  --output "$WORK_DIR/dex" \
  "${EXISTING_DEXES[@]}" \
  "${CLASS_FILES[@]}"

echo "==> [4/4] Repacking, zipaligning, and signing APK..."
python3 - "$RAW_APK" "$WORK_DIR/dex" "$WORK_DIR/repacked.apk" <<'PYEOF'
import re, sys, zipfile
from pathlib import Path

src_apk, dex_dir, dst_apk = sys.argv[1], Path(sys.argv[2]), sys.argv[3]
dex_re = re.compile(r"^classes\d*\.dex$")
dex_files = sorted(
    (p for p in dex_dir.iterdir() if p.is_file() and dex_re.match(p.name)),
    key=lambda p: (0 if p.name == "classes.dex" else int(p.name[len("classes"):-len(".dex")])),
)
if not dex_files:
    raise SystemExit(f"ERROR: d8 produced no classes*.dex files under {dex_dir}")

with zipfile.ZipFile(src_apk, "r") as zin, zipfile.ZipFile(dst_apk, "w") as zout:
    for item in zin.infolist():
        if item.filename.startswith("META-INF/") or dex_re.match(item.filename):
            continue
        data = zin.read(item.filename)
        info = zipfile.ZipInfo(item.filename, date_time=item.date_time)
        info.compress_type = item.compress_type
        info.create_system = item.create_system
        info.create_version = item.create_version
        info.extract_version = item.extract_version
        info.flag_bits = item.flag_bits & ~0x08
        info.internal_attr = item.internal_attr
        info.external_attr = item.external_attr
        info.extra = item.extra
        zout.writestr(info, data, compress_type=item.compress_type)
    for dex in dex_files:
        zout.write(dex, dex.name, compress_type=zipfile.ZIP_DEFLATED)
PYEOF

"$ZIPALIGN" -p -f 4 "$WORK_DIR/repacked.apk" "$WORK_DIR/aligned.apk"

if [[ -n "${ANDROID_KEYSTORE_PATH:-}" && -f "$ANDROID_KEYSTORE_PATH" ]]; then
  KEYSTORE="$ANDROID_KEYSTORE_PATH"
  KS_PASS="${ANDROID_KEYSTORE_PASS:-android}"
  KEY_PASS="${ANDROID_KEY_PASS:-$KS_PASS}"
  KS_ALIAS="${ANDROID_KEY_ALIAS:-ymrust}"
else
  KEYSTORE="$HOME/.android/ym-rust-dev.keystore"
  mkdir -p "$(dirname "$KEYSTORE")"
  KS_PASS="android"
  KEY_PASS="android"
  KS_ALIAS="ymrust"
  if [[ ! -f "$KEYSTORE" ]]; then
    NOCTUNE_KS_PASS="$KS_PASS" NOCTUNE_KEY_PASS="$KEY_PASS" "$KEYTOOL" -genkeypair -v \
      -keystore "$KEYSTORE" \
      -storepass:env NOCTUNE_KS_PASS \
      -keypass:env NOCTUNE_KEY_PASS \
      -alias "$KS_ALIAS" \
      -keyalg RSA -keysize 2048 -validity 10000 \
      -dname "CN=YM-Rust,O=NeXySssss,C=RU" >/dev/null
  fi
fi

if [[ -x "$BUILD_TOOLS/apksigner" ]]; then
  APKSIGNER_CMD=("$BUILD_TOOLS/apksigner")
elif [[ -f "$BUILD_TOOLS/lib/apksigner.jar" ]]; then
  APKSIGNER_CMD=("$JAVA" -jar "$BUILD_TOOLS/lib/apksigner.jar")
else
  echo "ERROR: apksigner not found under $BUILD_TOOLS" >&2
  exit 1
fi

NOCTUNE_KS_PASS="$KS_PASS" NOCTUNE_KEY_PASS="$KEY_PASS" "${APKSIGNER_CMD[@]}" sign \
  --ks "$KEYSTORE" \
  --ks-pass "env:NOCTUNE_KS_PASS" \
  --key-pass "env:NOCTUNE_KEY_PASS" \
  --ks-key-alias "$KS_ALIAS" \
  --out "$OUT_APK" \
  "$WORK_DIR/aligned.apk"

"${APKSIGNER_CMD[@]}" verify --verbose "$OUT_APK"
ls -lh "$OUT_APK"
echo "==> Done! Signed APK with Android Auto support: $OUT_APK"
