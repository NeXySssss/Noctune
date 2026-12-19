#!/usr/bin/env bash
set -euo pipefail

# Noctune Native iOS Builder (.app & .ipa) — standalone macOS script (Xcode + Rust + cmake)
#
# Usage:
#   ./scripts/build-ios-ipa.sh                                      # Release device IPA (ad-hoc signed, ready for TrollStore / AltStore / Sideloadly / Feather)
#   ./scripts/build-ios-ipa.sh --unsigned                           # Same as above (ad-hoc signed for TrollStore / sideloaders)
#   ./scripts/build-ios-ipa.sh --no-sign                            # Completely unsigned device IPA (for re-signers that prefer no existing signature)
#   ./scripts/build-ios-ipa.sh --sign "Apple Development: ..." \
#                              --profile ~/path/to/noctune.mobileprovision \
#                              [--bundle-id com.your.noctune] \
#                              [--install [DEVICE_UDID_OR_NAME]]
#   ./scripts/build-ios-ipa.sh --sim [--debug]                      # Build & launch on booted macOS iOS Simulator
#
# Options:
#   --unsigned | --trollstore | --adhoc   Ad-hoc signed aarch64-apple-ios IPA (default)
#   --no-sign                             Unsigned aarch64-apple-ios IPA (skips codesign)
#   --sign <IDENTITY>                     Codesign identity name or SHA-1 hash (`security find-identity -v -p codesigning`)
#   --profile <PATH>                      Path to .mobileprovision file (required with --sign)
#   --install [DEVICE]                    Install onto connected iPhone via `xcrun devicectl` (auto-picks device if omitted)
#   --sim                                 Build for iOS Simulator and launch on booted simulator
#   --debug                               Build debug profile instead of release
#   --bundle-id <ID>                      CFBundleIdentifier (default: ru.nexys.noctune; auto-matched from --profile if non-wildcard)
#   --out <PATH>                          Output .ipa path (default: dist/Noctune-iOS.ipa)
#   -h | --help                           Show this help

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
IOS_DEPLOYMENT_TARGET="15.0"
APP_NAME="Noctune"
BIN_NAME="noctune-mobile"
BUNDLE_ID="ru.nexys.noctune"
BUNDLE_ID_EXPLICIT=0
SIGN_MODE="adhoc" # adhoc | none | cert
SIGN_IDENTITY=""
PROVISION_PROFILE=""
INSTALL_DEVICE=""
DO_INSTALL=0
SIM_MODE=0
PROFILE="release"
OUT_IPA="${ROOT}/dist/Noctune-iOS.ipa"

usage() {
    sed -n '3,26p' "$0" | sed 's/^# \{0,1\}//'
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --unsigned|--trollstore|--adhoc)
            SIGN_MODE="adhoc"
            shift
            ;;
        --no-sign)
            SIGN_MODE="none"
            shift
            ;;
        --sign)
            SIGN_MODE="cert"
            SIGN_IDENTITY="${2:?--sign requires a signing identity}"
            shift 2
            ;;
        --profile)
            PROVISION_PROFILE="${2:?--profile requires a path to .mobileprovision}"
            shift 2
            ;;
        --install)
            DO_INSTALL=1
            if [[ $# -ge 2 && "$2" != -* ]]; then
                INSTALL_DEVICE="$2"
                shift 2
            else
                shift
            fi
            ;;
        --sim)
            SIM_MODE=1
            shift
            ;;
        --debug)
            PROFILE="debug"
            shift
            ;;
        --bundle-id)
            BUNDLE_ID="${2:?--bundle-id requires a value}"
            BUNDLE_ID_EXPLICIT=1
            shift 2
            ;;
        --out)
            OUT_IPA="${2:?--out requires a path}"
            shift 2
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "Unknown option: $1" >&2
            usage >&2
            exit 2
            ;;
    esac
done

if [[ "$(uname -s)" != "Darwin" ]]; then
    echo "ERROR: iOS builds require macOS with Xcode SDK (actool, codesign, iPhoneOS SDK)." >&2
    echo "Run this script on your Mac: ./scripts/build-ios-ipa.sh --unsigned" >&2
    exit 1
fi

# Auto-select /Applications/Xcode.app if active developer dir is CommandLineTools
if [[ -z "${DEVELOPER_DIR:-}" ]] && ! xcrun --sdk iphoneos --show-sdk-path >/dev/null 2>&1; then
    for cand in /Applications/Xcode.app/Contents/Developer /Applications/Xcode-*.app/Contents/Developer; do
        if [[ -d "$cand" ]]; then
            export DEVELOPER_DIR="$cand"
            echo "==> Auto-selected DEVELOPER_DIR=$DEVELOPER_DIR"
            break
        fi
    done
fi

for cmd in cargo rustup xcrun python3 cmake zip /usr/libexec/PlistBuddy /usr/bin/plutil; do
    if ! command -v "$cmd" >/dev/null 2>&1; then
        echo "ERROR: Required tool not found: $cmd" >&2
        if [[ "$cmd" == "cmake" ]]; then
            echo "Hint: install cmake with 'brew install cmake' (required by aws-lc-sys on iOS)." >&2
        fi
        exit 1
    fi
done

if [[ "$SIGN_MODE" == "cert" ]]; then
    if [[ -z "$PROVISION_PROFILE" || ! -f "$PROVISION_PROFILE" ]]; then
        echo "ERROR: --sign requires a valid --profile <path/to/profile.mobileprovision>" >&2
        exit 1
    fi
    PROVISION_PROFILE="$(cd "$(dirname "$PROVISION_PROFILE")" && pwd)/$(basename "$PROVISION_PROFILE")"
fi

mkdir -p "$(dirname "$OUT_IPA")"
OUT_IPA="$(cd "$(dirname "$OUT_IPA")" && pwd)/$(basename "$OUT_IPA")"

# Determine Rust target triple and Xcode SDK
if [[ "$SIM_MODE" -eq 1 ]]; then
    if [[ "$(uname -m)" == "arm64" ]]; then
        TARGET_TRIPLE="aarch64-apple-ios-sim"
    else
        TARGET_TRIPLE="x86_64-apple-ios"
    fi
    XCODE_SDK="iphonesimulator"
    PLATFORM_NAME="iPhoneSimulator"
else
    TARGET_TRIPLE="aarch64-apple-ios"
    XCODE_SDK="iphoneos"
    PLATFORM_NAME="iPhoneOS"
fi

if ! xcrun --sdk "$XCODE_SDK" --show-sdk-path >/dev/null 2>&1; then
    echo "ERROR: Xcode SDK '$XCODE_SDK' not found. Install full Xcode and run 'sudo xcode-select -s /Applications/Xcode.app'." >&2
    exit 1
fi

if ! rustup target list --installed | grep -qx "$TARGET_TRIPLE"; then
    echo "==> Installing Rust target: $TARGET_TRIPLE"
    rustup target add "$TARGET_TRIPLE"
fi

# If signing with a provisioning profile and user didn't pass --bundle-id explicitly,
# inspect the profile's application-identifier to prevent signing mismatches.
TMP_WORK="$(mktemp -d "${TMPDIR:-/tmp}/noctune-ios-build.XXXXXX")"
trap 'rm -rf "$TMP_WORK"' EXIT

ENTITLEMENTS_PLIST=""
if [[ "$SIGN_MODE" == "cert" ]]; then
    PROFILE_PLIST="$TMP_WORK/profile.plist"
    security cms -D -i "$PROVISION_PROFILE" > "$PROFILE_PLIST"
    ENTITLEMENTS_PLIST="$TMP_WORK/entitlements.plist"
    python3 - "$PROFILE_PLIST" "$ENTITLEMENTS_PLIST" <<'PY'
import plistlib, sys
with open(sys.argv[1], "rb") as f:
    prof = plistlib.load(f)
ent = prof.get("Entitlements", {})
with open(sys.argv[2], "wb") as f:
    plistlib.dump(ent, f, fmt=plistlib.FMT_XML)
PY
    if [[ "$BUNDLE_ID_EXPLICIT" -eq 0 ]]; then
        APP_ID_FULL="$(/usr/libexec/PlistBuddy -c 'Print :Entitlements:application-identifier' "$PROFILE_PLIST" 2>/dev/null || true)"
        if [[ -n "$APP_ID_FULL" && "$APP_ID_FULL" == *.* ]]; then
            PROFILE_BUNDLE_ID="${APP_ID_FULL#*.}"
            if [[ "$PROFILE_BUNDLE_ID" != *"*"* ]]; then
                BUNDLE_ID="$PROFILE_BUNDLE_ID"
                echo "==> Using bundle ID from provisioning profile: $BUNDLE_ID"
            fi
        fi
    fi
fi

TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target/apple}"
CARGO_FLAGS=(build -p noctune-mobile --bin "$BIN_NAME" --target "$TARGET_TRIPLE" --target-dir "$TARGET_DIR")
if [[ "$PROFILE" == "release" ]]; then
    CARGO_FLAGS+=(--release)
fi

echo "==> Building $BIN_NAME ($TARGET_TRIPLE, $PROFILE)..."
(
    cd "$ROOT"
    AWS_LC_SYS_CMAKE_BUILDER=1 \
    IPHONEOS_DEPLOYMENT_TARGET="$IOS_DEPLOYMENT_TARGET" \
    IPHONESIMULATOR_DEPLOYMENT_TARGET="$IOS_DEPLOYMENT_TARGET" \
    SDKROOT="$(xcrun --sdk "$XCODE_SDK" --show-sdk-path)" \
    cargo "${CARGO_FLAGS[@]}"
)

SRC_BIN="$TARGET_DIR/$TARGET_TRIPLE/$PROFILE/$BIN_NAME"
if [[ ! -f "$SRC_BIN" ]]; then
    echo "ERROR: Built Mach-O binary not found at $SRC_BIN" >&2
    exit 1
fi

APP_DIR="$TARGET_DIR/noctune-ios-app/$TARGET_TRIPLE/$PROFILE/${APP_NAME}.app"
rm -rf "$APP_DIR"
mkdir -p "$APP_DIR"

echo "==> Assembling ${APP_NAME}.app bundle..."
cp "$SRC_BIN" "$APP_DIR/$BIN_NAME"
chmod 755 "$APP_DIR/$BIN_NAME"
printf 'APPL????' > "$APP_DIR/PkgInfo"

# Stage Makepad runtime resources & exact FontAssetManifest (__mp_font_v1) fonts
echo "==> Staging Makepad resources & System font set..."
python3 - "$ROOT" "$SRC_BIN" "$APP_DIR" "$TARGET_TRIPLE" <<'PY'
import json, os, shutil, subprocess, sys
from pathlib import Path

root = Path(sys.argv[1])
bin_path = Path(sys.argv[2])
app_dir = Path(sys.argv[3])
target_triple = sys.argv[4]

FONT_EXTS = {".ttf", ".otf", ".ttc", ".woff", ".woff2"}

# 1. Extract Makepad font manifest (format=makepad.font-assets.v1) embedded in the Mach-O binary
data = bin_path.read_bytes()
marker = b"format=makepad.font-assets.v1\n"
allowed_fonts = set()
pos = 0
while True:
    idx = data.find(marker, pos)
    if idx < 0:
        break
    chunk = data[idx : idx + 16384]
    # Stop at first NUL byte or non-ASCII-printable byte other than \n
    end = 0
    while end < len(chunk) and (chunk[end] == 10 or 32 <= chunk[end] <= 126):
        end += 1
    text = chunk[:end].decode("utf-8", errors="ignore")
    for line in text.splitlines():
        if line.startswith("asset="):
            allowed_fonts.add(line[len("asset="):].strip())
        elif line.startswith("format=") or line.startswith("set="):
            continue
        else:
            break
    pos = idx + len(marker)

if not allowed_fonts:
    raise SystemExit("ERROR: Could not extract makepad.font-assets.v1 manifest from built binary")

# 2. Discover noctune-mobile + transitive dependency package directories via cargo metadata
meta_raw = subprocess.check_output(
    ["cargo", "metadata", "--format-version", "1", "--filter-platform", target_triple],
    cwd=str(root),
)
meta = json.loads(meta_raw)
pkgs_by_id = {p["id"]: p for p in meta["packages"]}
resolve_nodes = {n["id"]: n["dependencies"] for n in meta["resolve"]["nodes"]}

root_pkg = next(p for p in meta["packages"] if p["name"] == "noctune-mobile")
visited = set()
stack = [root_pkg["id"]]
while stack:
    pid = stack.pop()
    if pid in visited:
        continue
    visited.add(pid)
    for dep in resolve_nodes.get(pid, []):
        if dep not in visited:
            stack.append(dep)

copied_fonts = set()
non_font_count = 0
for pid in visited:
    pkg = pkgs_by_id[pid]
    crate_dir = Path(pkg["manifest_path"]).parent
    crate_mod = pkg["name"].replace("-", "_")
    for sub in ("resources", "fonts"):
        res_dir = crate_dir / sub
        if not res_dir.is_dir():
            continue
        dst_base = app_dir / "makepad" / crate_mod / sub
        for src in res_dir.rglob("*"):
            if not src.is_file():
                continue
            rel = src.relative_to(res_dir)
            # Skip Android-only assets
            if rel.parts and rel.parts[0] == "android":
                continue
            logical = f"{crate_mod}/{sub}/{rel.as_posix()}"
            is_font = src.suffix.lower() in FONT_EXTS
            if sub == "fonts" and not is_font:
                continue
            if is_font:
                if logical not in allowed_fonts:
                    continue
                copied_fonts.add(logical)
            else:
                non_font_count += 1
            dst = dst_base / rel
            dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(src, dst)

missing = sorted(allowed_fonts - copied_fonts)
if missing:
    raise SystemExit(f"ERROR: Missing declared Makepad font assets: {missing}")
print(f"    Staged {len(copied_fonts)} manifest fonts + {non_font_count} resource files.")
PY

# Assemble Info.plist from packaging/ios/Info.plist + live Xcode SDK metadata
SRC_PLIST="$ROOT/crates/noctune-mobile/packaging/ios/Info.plist"
DST_PLIST="$APP_DIR/Info.plist"
cp "$SRC_PLIST" "$DST_PLIST"

SDK_VERSION="$(xcrun --sdk "$XCODE_SDK" --show-sdk-version)"
SDK_BUILD="$(xcrun --sdk "$XCODE_SDK" --show-sdk-build-version)"
SDK_PLATFORM_VER="$(xcrun --sdk "$XCODE_SDK" --show-sdk-platform-version)"

python3 - "$DST_PLIST" "$BUNDLE_ID" "$BIN_NAME" "$PLATFORM_NAME" "$XCODE_SDK" "$SDK_VERSION" "$SDK_BUILD" "$SDK_PLATFORM_VER" <<'PY'
import plistlib, sys
plist_path, bundle_id, exe_name, platform_name, sdk_name, sdk_ver, sdk_build, plat_ver = sys.argv[1:]
with open(plist_path, "rb") as f:
    d = plistlib.load(f)
d["CFBundleIdentifier"] = bundle_id
d["CFBundleExecutable"] = exe_name
d["CFBundleInfoDictionaryVersion"] = "6.0"
d["CFBundleSupportedPlatforms"] = [platform_name]
d["DTCompiler"] = "com.apple.compilers.llvm.clang.1_0"
d["DTPlatformName"] = sdk_name
d["DTPlatformVersion"] = plat_ver
d["DTSDKName"] = f"{sdk_name}{sdk_ver}"
d["DTSDKBuild"] = sdk_build
with open(plist_path, "wb") as f:
    plistlib.dump(d, f, fmt=plistlib.FMT_XML)
PY

# Compile AppIcon Assets.xcassets into Assets.car + merge CFBundleIcons keys + copy fallback loose icons
XCASSETS_SRC="$ROOT/crates/noctune-mobile/packaging/ios/icons/Assets.xcassets"
if [[ -d "$XCASSETS_SRC/AppIcon.appiconset" ]]; then
    echo "==> Compiling Assets.xcassets (AppIcon)..."
    ACTOOL_PLIST="$TMP_WORK/actool-Info.plist"
    xcrun actool "$XCASSETS_SRC" \
        --compile "$APP_DIR" \
        --platform "$XCODE_SDK" \
        --minimum-deployment-target "$IOS_DEPLOYMENT_TARGET" \
        --app-icon AppIcon \
        --output-partial-info-plist "$ACTOOL_PLIST" >/dev/null
    if [[ -f "$ACTOOL_PLIST" ]]; then
        /usr/libexec/PlistBuddy -c "Merge $ACTOOL_PLIST" "$DST_PLIST" >/dev/null
    fi
    # Loose fallback icons alongside Assets.car (iOS convention for TrollStore / sideloaders)
    ICONSET="$XCASSETS_SRC/AppIcon.appiconset"
    [[ -f "$ICONSET/AppIcon120x120.png" ]] && cp "$ICONSET/AppIcon120x120.png" "$APP_DIR/AppIcon60x60@2x.png"
    [[ -f "$ICONSET/AppIcon180x180.png" ]] && cp "$ICONSET/AppIcon180x180.png" "$APP_DIR/AppIcon60x60@3x.png"
    [[ -f "$ICONSET/AppIcon152x152.png" ]] && cp "$ICONSET/AppIcon152x152.png" "$APP_DIR/AppIcon76x76@2x~ipad.png"
    [[ -f "$ICONSET/AppIcon167x167.png" ]] && cp "$ICONSET/AppIcon167x167.png" "$APP_DIR/AppIcon83.5x83.5@2x~ipad.png"
fi

/usr/bin/plutil -lint "$DST_PLIST" >/dev/null

# Simulator launch mode
if [[ "$SIM_MODE" -eq 1 ]]; then
    codesign --force --deep --sign - "$APP_DIR"
    echo "==> Installing into booted iOS Simulator..."
    xcrun simctl install booted "$APP_DIR"
    echo "==> Launching $BUNDLE_ID on Simulator..."
    exec xcrun simctl launch --console booted "$BUNDLE_ID"
fi

# Code signing for device IPA
case "$SIGN_MODE" in
    cert)
        echo "==> Signing ${APP_NAME}.app with identity: $SIGN_IDENTITY"
        cp "$PROVISION_PROFILE" "$APP_DIR/embedded.mobileprovision"
        codesign --force --deep --sign "$SIGN_IDENTITY" --entitlements "$ENTITLEMENTS_PLIST" --timestamp=none "$APP_DIR"
        codesign --verify --deep --strict "$APP_DIR"
        ;;
    adhoc)
        echo "==> Ad-hoc signing ${APP_NAME}.app (TrollStore / jailbreak / AltStore / Sideloadly compatible)..."
        codesign --force --deep --sign - "$APP_DIR"
        ;;
    none)
        echo "==> Leaving ${APP_NAME}.app unsigned (--no-sign)..."
        ;;
esac

# Package .ipa (Payload/Noctune.app)
mkdir -p "$(dirname "$OUT_IPA")"
rm -f "$OUT_IPA"
STAGE_DIR="$TMP_WORK/ipa_stage"
mkdir -p "$STAGE_DIR/Payload"
cp -R "$APP_DIR" "$STAGE_DIR/Payload/${APP_NAME}.app"
echo "==> Packing IPA: $OUT_IPA"
(cd "$STAGE_DIR" && zip -qr -y "$OUT_IPA" Payload)

SIZE_MB="$(du -sh "$OUT_IPA" | awk '{print $1}')"
echo ""
echo "DONE: $OUT_IPA ($SIZE_MB)"
echo "  Bundle ID: $BUNDLE_ID"
echo "  Target:    $TARGET_TRIPLE ($PROFILE)"
echo "  Signing:   $SIGN_MODE"

if [[ "$DO_INSTALL" -eq 1 ]]; then
    if [[ -z "$INSTALL_DEVICE" ]]; then
        INSTALL_DEVICE="$(xcrun devicectl list devices 2>/dev/null | awk '/connected|available/ { for (i=1;i<=NF;i++) if ($i ~ /^[0-9A-Fa-f-]{36}$/) { print $i; exit } }')"
    fi
    if [[ -z "$INSTALL_DEVICE" ]]; then
        echo "ERROR: No connected iOS device found via 'xcrun devicectl list devices'." >&2
        exit 1
    fi
    echo "==> Installing onto iOS device: $INSTALL_DEVICE"
    xcrun devicectl device install app --device "$INSTALL_DEVICE" "$APP_DIR"
    echo "==> Launching $BUNDLE_ID on $INSTALL_DEVICE..."
    xcrun devicectl device process launch --device "$INSTALL_DEVICE" "$BUNDLE_ID" || true
fi
