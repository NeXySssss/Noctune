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
#   ./scripts/build-ios-ipa.sh --xcode                              # Generate & open Xcode wrapper project (1-click Cmd+R with free Apple ID Personal Team)
#   ./scripts/build-ios-ipa.sh --sim [--debug]                      # Build & launch on booted macOS iOS Simulator
#
# Options:
#   --unsigned | --trollstore | --adhoc   Ad-hoc signed aarch64-apple-ios IPA (default)
#   --no-sign                             Unsigned aarch64-apple-ios IPA (skips codesign)
#   --xcode                               Generate Xcode wrapper project around built Noctune.app and open in Xcode (ideal for free 7-day Apple ID signing)
#   --sign <IDENTITY>                     Codesign identity name or SHA-1 hash (`security find-identity -v -p codesigning`)
#   --profile <PATH>                      Path to .mobileprovision file (required with --sign)
#   --install [DEVICE]                    Install onto connected iPhone via `xcrun devicectl` (auto-picks device if omitted)
#   --sim                                 Build for iOS Simulator and launch on booted simulator
#   --debug                               Build debug profile instead of release
#   --bundle-id <ID>                      CFBundleIdentifier (default: ru.nexys.noctune; auto-matched from --profile if non-wildcard)
#   --no-live-activity                    Skip Swift Live Activity framework/extension targets in --xcode project
#   --app-group <GROUP_ID>                Enable optional App Group cover sharing for Live Activities (paid cert / TrollStore)
#   --export-live-activity <DIR>          Build & export NoctuneLiveActivityHost.framework + NoctuneLiveActivity.appex into <DIR>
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
XCODE_MODE=0
WITH_LIVE_ACTIVITY=1
APP_GROUP_ID=""
EXPORT_LA_DIR=""
PROFILE="release"
OUT_IPA="${ROOT}/dist/Noctune-iOS.ipa"

usage() {
    sed -n '4,31p' "$0" | sed 's/^# \{0,1\}//'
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
        --xcode)
            XCODE_MODE=1
            shift
            ;;
        --no-live-activity)
            WITH_LIVE_ACTIVITY=0
            shift
            ;;
        --app-group)
            APP_GROUP_ID="${2:?--app-group requires a group identifier}"
            shift 2
            ;;
        --export-live-activity)
            EXPORT_LA_DIR="${2:?--export-live-activity requires a directory}"
            XCODE_MODE=1
            shift 2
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

if [[ "$DO_INSTALL" -eq 1 && "$SIM_MODE" -eq 0 && "$SIGN_MODE" != "cert" ]]; then
    echo "ERROR: --install requires --sign <IDENTITY> --profile <PATH> for physical device installation." >&2
    exit 1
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
    python3 - "$PROFILE_PLIST" "$ENTITLEMENTS_PLIST" "$APP_GROUP_ID" <<'PY'
import plistlib, sys
with open(sys.argv[1], "rb") as f:
    prof = plistlib.load(f)
ent = dict(prof.get("Entitlements", {}))
app_group = sys.argv[3].strip()
if app_group:
    groups = list(ent.get("com.apple.security.application-groups", []))
    if app_group not in groups:
        groups.append(app_group)
    ent["com.apple.security.application-groups"] = groups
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
CARGO_FLAGS=(build --manifest-path "$ROOT/crates/noctune-mobile/Cargo.toml" -p noctune-mobile --bin "$BIN_NAME" --target "$TARGET_TRIPLE" --target-dir "$TARGET_DIR")
if [[ "$PROFILE" == "release" ]]; then
    CARGO_FLAGS+=(--release)
fi

echo "==> Building $BIN_NAME ($TARGET_TRIPLE, $PROFILE)..."
(
    cd "$ROOT"
    SDK_PATH="$(xcrun --sdk "$XCODE_SDK" --show-sdk-path)"
    if [[ "$TARGET_TRIPLE" == "x86_64-apple-ios" ]]; then
        BINDGEN_ARCH="x86_64"
    else
        BINDGEN_ARCH="arm64"
    fi
    BINDGEN_ARGS="--target=${BINDGEN_ARCH}-apple-ios${IOS_DEPLOYMENT_TARGET} -isysroot ${SDK_PATH}"
    if [[ "$SIM_MODE" -eq 1 ]]; then
        BINDGEN_ARGS="--target=${BINDGEN_ARCH}-apple-ios${IOS_DEPLOYMENT_TARGET}-simulator -isysroot ${SDK_PATH}"
    fi
    AWS_LC_SYS_CMAKE_BUILDER=1 \
    IPHONEOS_DEPLOYMENT_TARGET="$IOS_DEPLOYMENT_TARGET" \
    IPHONESIMULATOR_DEPLOYMENT_TARGET="$IOS_DEPLOYMENT_TARGET" \
    SDKROOT="$SDK_PATH" \
    BINDGEN_EXTRA_CLANG_ARGS_aarch64_apple_ios="$BINDGEN_ARGS" \
    BINDGEN_EXTRA_CLANG_ARGS_aarch64_apple_ios_sim="$BINDGEN_ARGS" \
    BINDGEN_EXTRA_CLANG_ARGS_x86_64_apple_ios="$BINDGEN_ARGS" \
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
    [
        "cargo",
        "metadata",
        "--manifest-path",
        str(root / "crates/noctune-mobile/Cargo.toml"),
        "--format-version",
        "1",
        "--filter-platform",
        target_triple,
    ],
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

python3 - "$DST_PLIST" "$BUNDLE_ID" "$BIN_NAME" "$PLATFORM_NAME" "$XCODE_SDK" "$SDK_VERSION" "$SDK_BUILD" "$SDK_PLATFORM_VER" "$APP_GROUP_ID" <<'PY'
import plistlib, sys
plist_path, bundle_id, exe_name, platform_name, sdk_name, sdk_ver, sdk_build, plat_ver, app_group = sys.argv[1:]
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
app_group = app_group.strip()
if app_group:
    d["NoctuneAppGroupID"] = app_group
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
        if [[ -n "$APP_GROUP_ID" ]]; then
            ADHOC_ENTITLEMENTS="$TMP_WORK/adhoc-entitlements.plist"
            python3 - "$ADHOC_ENTITLEMENTS" "$APP_GROUP_ID" <<'PY'
import plistlib, sys
ent = {"com.apple.security.application-groups": [sys.argv[2].strip()]}
with open(sys.argv[1], "wb") as f:
    plistlib.dump(ent, f, fmt=plistlib.FMT_XML)
PY
            codesign --force --deep --sign - --entitlements "$ADHOC_ENTITLEMENTS" "$APP_DIR"
        else
            codesign --force --deep --sign - "$APP_DIR"
        fi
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

if [[ "$XCODE_MODE" -eq 1 ]]; then
    PROJ_DIR="$TARGET_DIR/NoctuneXcode"
    echo "==> Generating Xcode project: $PROJ_DIR/Noctune.xcodeproj (live_activity=$WITH_LIVE_ACTIVITY)"
    python3 - "$ROOT" "$PROJ_DIR" "$APP_DIR" "$SRC_BIN" "$BUNDLE_ID" "$PROFILE" "$WITH_LIVE_ACTIVITY" "$APP_GROUP_ID" "$BUNDLE_ID_EXPLICIT" <<'PY'
import os, plistlib, re, shutil, sys
from pathlib import Path

root = Path(sys.argv[1])
proj_dir = Path(sys.argv[2])
app_dir = Path(sys.argv[3])
src_bin = Path(sys.argv[4])
bundle_id = sys.argv[5]
profile = sys.argv[6]
with_la = sys.argv[7] == "1"
app_group = sys.argv[8].strip()
bundle_id_explicit = sys.argv[9] == "1"
cfg_name = "Debug" if profile == "debug" else "Release"

existing_team = None
old_pbx = proj_dir / "Noctune.xcodeproj/project.pbxproj"
if old_pbx.is_file():
    old_pbx_text = old_pbx.read_text(errors="ignore")
    m = re.search(r'DEVELOPMENT_TEAM\s*=\s*"?([A-Z0-9]+)"?\s*;', old_pbx_text)
    if m:
        existing_team = m.group(1)
    if not bundle_id_explicit:
        m_bid = re.search(r'PRODUCT_BUNDLE_IDENTIFIER\s*=\s*"?([^";]+)"?\s*;', old_pbx_text)
        if m_bid:
            bid = m_bid.group(1)
            for suffix in (".LiveActivityHost", ".LiveActivity"):
                if bid.endswith(suffix):
                    bid = bid[:-len(suffix)]
                    break
            bundle_id = bid
team_line = f'\t\t\t\tDEVELOPMENT_TEAM = {existing_team};\n' if existing_team else ''

if proj_dir.exists():
    shutil.rmtree(proj_dir)
(proj_dir / "Noctune.xcodeproj/xcshareddata/xcschemes").mkdir(parents=True)
(proj_dir / "Noctune").mkdir(parents=True)

with open(root / "crates/noctune-mobile/packaging/ios/Info.plist", "rb") as f:
    d = plistlib.load(f)
current_project_version = str(d.get("CFBundleVersion", "1"))
marketing_version = str(d.get("CFBundleShortVersionString", "1.0.0"))
d["CFBundleIdentifier"] = "$(PRODUCT_BUNDLE_IDENTIFIER)"
d["CFBundleExecutable"] = "$(EXECUTABLE_NAME)"
d["CFBundleInfoDictionaryVersion"] = "6.0"
d.pop("UIDeviceFamily", None)
if app_group:
    d["NoctuneAppGroupID"] = app_group
with open(proj_dir / "Noctune/Info.plist", "wb") as f:
    plistlib.dump(d, f, fmt=plistlib.FMT_XML)

shutil.copytree(
    root / "crates/noctune-mobile/packaging/ios/icons/Assets.xcassets",
    proj_dir / "Noctune/Assets.xcassets",
)

ent_line_app = ""
ent_line_ext = ""
if app_group:
    ent_xml = plistlib.dumps({"com.apple.security.application-groups": [app_group]}, fmt=plistlib.FMT_XML)
    (proj_dir / "Noctune/Noctune.entitlements").write_bytes(ent_xml)
    ent_line_app = '\t\t\t\tCODE_SIGN_ENTITLEMENTS = Noctune/Noctune.entitlements;\n'

la_src = root / "crates/noctune-mobile/packaging/ios/live_activity"
if with_la and la_src.is_dir():
    shutil.copytree(la_src, proj_dir / "LiveActivity")
    if app_group:
        (proj_dir / "LiveActivity/Extension/NoctuneLiveActivity.entitlements").write_bytes(ent_xml)
        ent_line_ext = '\t\t\t\tCODE_SIGN_ENTITLEMENTS = LiveActivity/Extension/NoctuneLiveActivity.entitlements;\n'
        ext_plist_path = proj_dir / "LiveActivity/Extension/Info.plist"
        with open(ext_plist_path, "rb") as f:
            ed = plistlib.load(f)
        ed["NoctuneAppGroupID"] = app_group
        with open(ext_plist_path, "wb") as f:
            plistlib.dump(ed, f, fmt=plistlib.FMT_XML)
else:
    with_la = False

app_dir_escaped = str(app_dir).replace("\\", "\\\\").replace('"', '\\"')
src_bin_escaped = str(src_bin).replace("\\", "\\\\").replace('"', '\\"')
shell_script = (
    "set -euo pipefail\\n"
    f'SRC_BIN=\\"{src_bin_escaped}\\"\\n'
    f'SRC_APP=\\"{app_dir_escaped}\\"\\n'
    'DST_APP=\\"${TARGET_BUILD_DIR}/${WRAPPER_NAME}\\"\\n'
    'if [[ ! -f \\"$SRC_BIN\\" ]]; then\\n'
    '  echo \\"error: Prebuilt Noctune binary missing at $SRC_BIN\\" >&2\\n'
    '  exit 1\\n'
    'fi\\n'
    'mkdir -p \\"$DST_APP\\"\\n'
    'cp -f \\"$SRC_BIN\\" \\"$DST_APP/${EXECUTABLE_NAME}\\"\\n'
    'chmod 755 \\"$DST_APP/${EXECUTABLE_NAME}\\"\\n'
    'codesign --remove-signature \\"$DST_APP/${EXECUTABLE_NAME}\\" 2>/dev/null || true\\n'
    'rm -rf \\"$DST_APP/makepad\\"\\n'
    'cp -R \\"$SRC_APP/makepad\\" \\"$DST_APP/makepad\\"\\n'
    'for f in AppIcon60x60@2x.png AppIcon60x60@3x.png AppIcon76x76@2x~ipad.png AppIcon83.5x83.5@2x~ipad.png; do\\n'
    '  if [[ -f \\"$SRC_APP/$f\\" ]]; then cp -f \\"$SRC_APP/$f\\" \\"$DST_APP/$f\\"; fi\\n'
    'done\\n'
)

if with_la:
    extra_build_files = '''
		BB0000010000000000000001 /* NoctuneLiveActivityAttributes.swift in Sources (Host) */ = {isa = PBXBuildFile; fileRef = BB0000020000000000000001 /* NoctuneLiveActivityAttributes.swift */; };
		BB0000010000000000000002 /* NoctuneLiveActivityIntents.swift in Sources (Host) */ = {isa = PBXBuildFile; fileRef = BB0000020000000000000002 /* NoctuneLiveActivityIntents.swift */; };
		BB0000010000000000000003 /* NoctuneLiveActivityHost.swift in Sources (Host) */ = {isa = PBXBuildFile; fileRef = BB0000020000000000000003 /* NoctuneLiveActivityHost.swift */; };
		BB0000010000000000000004 /* NoctuneLiveActivityAttributes.swift in Sources (Ext) */ = {isa = PBXBuildFile; fileRef = BB0000020000000000000001 /* NoctuneLiveActivityAttributes.swift */; };
		BB0000010000000000000005 /* NoctuneLiveActivityIntents.swift in Sources (Ext) */ = {isa = PBXBuildFile; fileRef = BB0000020000000000000002 /* NoctuneLiveActivityIntents.swift */; };
		BB0000010000000000000006 /* NoctuneLiveActivityWidget.swift in Sources (Ext) */ = {isa = PBXBuildFile; fileRef = BB0000020000000000000004 /* NoctuneLiveActivityWidget.swift */; };
		BB0000010000000000000007 /* NoctuneLiveActivityHost.framework in Embed Frameworks */ = {isa = PBXBuildFile; fileRef = BB0000020000000000000007 /* NoctuneLiveActivityHost.framework */; settings = {ATTRIBUTES = (CodeSignOnCopy, RemoveHeadersOnCopy, ); }; };
		BB0000010000000000000008 /* NoctuneLiveActivity.appex in Embed Foundation Extensions */ = {isa = PBXBuildFile; fileRef = BB0000020000000000000008 /* NoctuneLiveActivity.appex */; settings = {ATTRIBUTES = (RemoveHeadersOnCopy, ); }; };'''
    extra_file_refs = '''
		BB0000020000000000000001 /* NoctuneLiveActivityAttributes.swift */ = {isa = PBXFileReference; lastKnownFileType = sourcecode.swift; path = Shared/NoctuneLiveActivityAttributes.swift; sourceTree = "<group>"; };
		BB0000020000000000000002 /* NoctuneLiveActivityIntents.swift */ = {isa = PBXFileReference; lastKnownFileType = sourcecode.swift; path = Shared/NoctuneLiveActivityIntents.swift; sourceTree = "<group>"; };
		BB0000020000000000000003 /* NoctuneLiveActivityHost.swift */ = {isa = PBXFileReference; lastKnownFileType = sourcecode.swift; path = Host/NoctuneLiveActivityHost.swift; sourceTree = "<group>"; };
		BB0000020000000000000004 /* NoctuneLiveActivityWidget.swift */ = {isa = PBXFileReference; lastKnownFileType = sourcecode.swift; path = Extension/NoctuneLiveActivityWidget.swift; sourceTree = "<group>"; };
		BB0000020000000000000005 /* Host Info.plist */ = {isa = PBXFileReference; lastKnownFileType = text.plist.xml; path = Host/Info.plist; sourceTree = "<group>"; };
		BB0000020000000000000006 /* Extension Info.plist */ = {isa = PBXFileReference; lastKnownFileType = text.plist.xml; path = Extension/Info.plist; sourceTree = "<group>"; };
		BB0000020000000000000007 /* NoctuneLiveActivityHost.framework */ = {isa = PBXFileReference; explicitFileType = wrapper.framework; includeInIndex = 0; path = NoctuneLiveActivityHost.framework; sourceTree = BUILT_PRODUCTS_DIR; };
		BB0000020000000000000008 /* NoctuneLiveActivity.appex */ = {isa = PBXFileReference; explicitFileType = "wrapper.app-extension"; includeInIndex = 0; path = NoctuneLiveActivity.appex; sourceTree = BUILT_PRODUCTS_DIR; };'''
    main_group_la = '\t\t\t\tBB0000030000000000000001 /* LiveActivity */,\n'
    products_la = (
        '\t\t\t\tBB0000020000000000000007 /* NoctuneLiveActivityHost.framework */,\n'
        '\t\t\t\tBB0000020000000000000008 /* NoctuneLiveActivity.appex */,\n'
    )
    la_group_def = '''
		BB0000030000000000000001 /* LiveActivity */ = {
			isa = PBXGroup;
			children = (
				BB0000020000000000000001 /* NoctuneLiveActivityAttributes.swift */,
				BB0000020000000000000002 /* NoctuneLiveActivityIntents.swift */,
				BB0000020000000000000003 /* NoctuneLiveActivityHost.swift */,
				BB0000020000000000000004 /* NoctuneLiveActivityWidget.swift */,
				BB0000020000000000000005 /* Host Info.plist */,
				BB0000020000000000000006 /* Extension Info.plist */,
			);
			path = LiveActivity;
			sourceTree = "<group>";
		};'''
    app_extra_phases = (
        '\t\t\t\tBB0000060000000000000001 /* Embed Frameworks */,\n'
        '\t\t\t\tBB0000060000000000000002 /* Embed Foundation Extensions */,\n'
    )
    app_deps = (
        '\t\t\t\tBB00000B0000000000000001 /* PBXTargetDependency */,\n'
        '\t\t\t\tBB00000B0000000000000002 /* PBXTargetDependency */,\n'
    )
    extra_targets = '''
		BB0000040000000000000001 /* NoctuneLiveActivityHost */ = {
			isa = PBXNativeTarget;
			buildConfigurationList = BB0000070000000000000001 /* Build configuration list for PBXNativeTarget "NoctuneLiveActivityHost" */;
			buildPhases = (
				BB0000050000000000000001 /* Sources */,
			);
			buildRules = (
			);
			dependencies = (
			);
			name = NoctuneLiveActivityHost;
			productName = NoctuneLiveActivityHost;
			productReference = BB0000020000000000000007 /* NoctuneLiveActivityHost.framework */;
			productType = "com.apple.product-type.framework";
		};
		BB0000040000000000000002 /* NoctuneLiveActivity */ = {
			isa = PBXNativeTarget;
			buildConfigurationList = BB0000070000000000000002 /* Build configuration list for PBXNativeTarget "NoctuneLiveActivity" */;
			buildPhases = (
				BB0000050000000000000002 /* Sources */,
			);
			buildRules = (
			);
			dependencies = (
			);
			name = NoctuneLiveActivity;
			productName = NoctuneLiveActivity;
			productReference = BB0000020000000000000008 /* NoctuneLiveActivity.appex */;
			productType = "com.apple.product-type.app-extension";
		};'''
    extra_proj_attrs = '''
					BB0000040000000000000001 = {
						ProvisioningStyle = Automatic;
					};
					BB0000040000000000000002 = {
						ProvisioningStyle = Automatic;
					};'''
    extra_proj_targets = (
        '\t\t\t\tBB0000040000000000000001 /* NoctuneLiveActivityHost */,\n'
        '\t\t\t\tBB0000040000000000000002 /* NoctuneLiveActivity */,\n'
    )
    extra_sections = f'''
/* Begin PBXContainerItemProxy section */
		BB00000A0000000000000001 /* PBXContainerItemProxy */ = {{
			isa = PBXContainerItemProxy;
			containerPortal = AA0000080000000000000001 /* Project object */;
			proxyType = 1;
			remoteGlobalIDString = BB0000040000000000000001;
			remoteInfo = NoctuneLiveActivityHost;
		}};
		BB00000A0000000000000002 /* PBXContainerItemProxy */ = {{
			isa = PBXContainerItemProxy;
			containerPortal = AA0000080000000000000001 /* Project object */;
			proxyType = 1;
			remoteGlobalIDString = BB0000040000000000000002;
			remoteInfo = NoctuneLiveActivity;
		}};
/* End PBXContainerItemProxy section */

/* Begin PBXCopyFilesBuildPhase section */
		BB0000060000000000000001 /* Embed Frameworks */ = {{
			isa = PBXCopyFilesBuildPhase;
			buildActionMask = 2147483647;
			dstPath = "";
			dstSubfolderSpec = 10;
			files = (
				BB0000010000000000000007 /* NoctuneLiveActivityHost.framework in Embed Frameworks */,
			);
			name = "Embed Frameworks";
			runOnlyForDeploymentPostprocessing = 0;
		}};
		BB0000060000000000000002 /* Embed Foundation Extensions */ = {{
			isa = PBXCopyFilesBuildPhase;
			buildActionMask = 2147483647;
			dstPath = "";
			dstSubfolderSpec = 13;
			files = (
				BB0000010000000000000008 /* NoctuneLiveActivity.appex in Embed Foundation Extensions */,
			);
			name = "Embed Foundation Extensions";
			runOnlyForDeploymentPostprocessing = 0;
		}};
/* End PBXCopyFilesBuildPhase section */

/* Begin PBXSourcesBuildPhase section */
		BB0000050000000000000001 /* Sources */ = {{
			isa = PBXSourcesBuildPhase;
			buildActionMask = 2147483647;
			files = (
				BB0000010000000000000001 /* NoctuneLiveActivityAttributes.swift in Sources (Host) */,
				BB0000010000000000000002 /* NoctuneLiveActivityIntents.swift in Sources (Host) */,
				BB0000010000000000000003 /* NoctuneLiveActivityHost.swift in Sources (Host) */,
			);
			runOnlyForDeploymentPostprocessing = 0;
		}};
		BB0000050000000000000002 /* Sources */ = {{
			isa = PBXSourcesBuildPhase;
			buildActionMask = 2147483647;
			files = (
				BB0000010000000000000004 /* NoctuneLiveActivityAttributes.swift in Sources (Ext) */,
				BB0000010000000000000005 /* NoctuneLiveActivityIntents.swift in Sources (Ext) */,
				BB0000010000000000000006 /* NoctuneLiveActivityWidget.swift in Sources (Ext) */,
			);
			runOnlyForDeploymentPostprocessing = 0;
		}};
/* End PBXSourcesBuildPhase section */

/* Begin PBXTargetDependency section */
		BB00000B0000000000000001 /* PBXTargetDependency */ = {{
			isa = PBXTargetDependency;
			target = BB0000040000000000000001 /* NoctuneLiveActivityHost */;
			targetProxy = BB00000A0000000000000001 /* PBXContainerItemProxy */;
		}};
		BB00000B0000000000000002 /* PBXTargetDependency */ = {{
			isa = PBXTargetDependency;
			target = BB0000040000000000000002 /* NoctuneLiveActivity */;
			targetProxy = BB00000A0000000000000002 /* PBXContainerItemProxy */;
		}};
/* End PBXTargetDependency section */
'''
    extra_build_cfgs = f'''
		BB0000090000000000000001 /* Debug */ = {{
			isa = XCBuildConfiguration;
			buildSettings = {{
				CODE_SIGN_STYLE = Automatic;
				CURRENT_PROJECT_VERSION = {current_project_version};
				DEFINES_MODULE = YES;
{team_line}				DYLIB_INSTALL_NAME_BASE = "@rpath";
				GENERATE_INFOPLIST_FILE = NO;
				INFOPLIST_FILE = LiveActivity/Host/Info.plist;
				IPHONEOS_DEPLOYMENT_TARGET = 15.0;
				LD_RUNPATH_SEARCH_PATHS = ("$(inherited)", "@executable_path/Frameworks", "@loader_path/Frameworks", );
				MARKETING_VERSION = {marketing_version};
				OTHER_LDFLAGS = ("-weak_framework", "ActivityKit", "-weak_framework", "AppIntents", );
				PRODUCT_BUNDLE_IDENTIFIER = "{bundle_id}.LiveActivityHost";
				PRODUCT_NAME = "$(TARGET_NAME)";
				SKIP_INSTALL = YES;
				SWIFT_VERSION = 5.0;
				TARGETED_DEVICE_FAMILY = "1,2";
			}};
			name = Debug;
		}};
		BB0000090000000000000002 /* Release */ = {{
			isa = XCBuildConfiguration;
			buildSettings = {{
				CODE_SIGN_STYLE = Automatic;
				CURRENT_PROJECT_VERSION = {current_project_version};
				DEFINES_MODULE = YES;
{team_line}				DYLIB_INSTALL_NAME_BASE = "@rpath";
				GENERATE_INFOPLIST_FILE = NO;
				INFOPLIST_FILE = LiveActivity/Host/Info.plist;
				IPHONEOS_DEPLOYMENT_TARGET = 15.0;
				LD_RUNPATH_SEARCH_PATHS = ("$(inherited)", "@executable_path/Frameworks", "@loader_path/Frameworks", );
				MARKETING_VERSION = {marketing_version};
				OTHER_LDFLAGS = ("-weak_framework", "ActivityKit", "-weak_framework", "AppIntents", );
				PRODUCT_BUNDLE_IDENTIFIER = "{bundle_id}.LiveActivityHost";
				PRODUCT_NAME = "$(TARGET_NAME)";
				SKIP_INSTALL = YES;
				SWIFT_VERSION = 5.0;
				TARGETED_DEVICE_FAMILY = "1,2";
			}};
			name = Release;
		}};
		BB0000090000000000000003 /* Debug */ = {{
			isa = XCBuildConfiguration;
			buildSettings = {{
{ent_line_ext}				CODE_SIGN_STYLE = Automatic;
				CURRENT_PROJECT_VERSION = {current_project_version};
{team_line}				GENERATE_INFOPLIST_FILE = NO;
				INFOPLIST_FILE = LiveActivity/Extension/Info.plist;
				IPHONEOS_DEPLOYMENT_TARGET = 16.1;
				LD_RUNPATH_SEARCH_PATHS = ("$(inherited)", "@executable_path/Frameworks", "@executable_path/../../Frameworks", );
				MARKETING_VERSION = {marketing_version};
				OTHER_LDFLAGS = ("-framework", "WidgetKit", "-framework", "SwiftUI", "-framework", "ActivityKit", "-weak_framework", "AppIntents", );
				PRODUCT_BUNDLE_IDENTIFIER = "{bundle_id}.LiveActivity";
				PRODUCT_NAME = "$(TARGET_NAME)";
				SKIP_INSTALL = YES;
				SWIFT_VERSION = 5.0;
				TARGETED_DEVICE_FAMILY = "1,2";
			}};
			name = Debug;
		}};
		BB0000090000000000000004 /* Release */ = {{
			isa = XCBuildConfiguration;
			buildSettings = {{
{ent_line_ext}				CODE_SIGN_STYLE = Automatic;
				CURRENT_PROJECT_VERSION = {current_project_version};
{team_line}				GENERATE_INFOPLIST_FILE = NO;
				INFOPLIST_FILE = LiveActivity/Extension/Info.plist;
				IPHONEOS_DEPLOYMENT_TARGET = 16.1;
				LD_RUNPATH_SEARCH_PATHS = ("$(inherited)", "@executable_path/Frameworks", "@executable_path/../../Frameworks", );
				MARKETING_VERSION = {marketing_version};
				OTHER_LDFLAGS = ("-framework", "WidgetKit", "-framework", "SwiftUI", "-framework", "ActivityKit", "-weak_framework", "AppIntents", );
				PRODUCT_BUNDLE_IDENTIFIER = "{bundle_id}.LiveActivity";
				PRODUCT_NAME = "$(TARGET_NAME)";
				SKIP_INSTALL = YES;
				SWIFT_VERSION = 5.0;
				TARGETED_DEVICE_FAMILY = "1,2";
			}};
			name = Release;
		}};'''
    extra_cfg_lists = f'''
		BB0000070000000000000001 /* Build configuration list for PBXNativeTarget "NoctuneLiveActivityHost" */ = {{
			isa = XCConfigurationList;
			buildConfigurations = (
				BB0000090000000000000001 /* Debug */,
				BB0000090000000000000002 /* Release */,
			);
			defaultConfigurationIsVisible = 0;
			defaultConfigurationName = {cfg_name};
		}};
		BB0000070000000000000002 /* Build configuration list for PBXNativeTarget "NoctuneLiveActivity" */ = {{
			isa = XCConfigurationList;
			buildConfigurations = (
				BB0000090000000000000003 /* Debug */,
				BB0000090000000000000004 /* Release */,
			);
			defaultConfigurationIsVisible = 0;
			defaultConfigurationName = {cfg_name};
		}};'''
else:
    extra_build_files = ""
    extra_file_refs = ""
    main_group_la = ""
    products_la = ""
    la_group_def = ""
    app_extra_phases = ""
    app_deps = ""
    extra_targets = ""
    extra_proj_attrs = ""
    extra_proj_targets = ""
    extra_sections = ""
    extra_build_cfgs = ""
    extra_cfg_lists = ""

pbx = f'''// !$*UTF8*$!
{{
	archiveVersion = 1;
	classes = {{
	}};
	objectVersion = 56;
	objects = {{

/* Begin PBXBuildFile section */
		AA0000010000000000000001 /* Assets.xcassets in Resources */ = {{isa = PBXBuildFile; fileRef = AA0000020000000000000001 /* Assets.xcassets */; }};{extra_build_files}
/* End PBXBuildFile section */

/* Begin PBXFileReference section */
		AA0000020000000000000001 /* Assets.xcassets */ = {{isa = PBXFileReference; lastKnownFileType = folder.assetcatalog; path = Assets.xcassets; sourceTree = "<group>"; }};
		AA0000020000000000000002 /* Info.plist */ = {{isa = PBXFileReference; lastKnownFileType = text.plist.xml; path = Info.plist; sourceTree = "<group>"; }};
		AA0000020000000000000003 /* Noctune.app */ = {{isa = PBXFileReference; explicitFileType = wrapper.application; includeInIndex = 0; path = Noctune.app; sourceTree = BUILT_PRODUCTS_DIR; }};{extra_file_refs}
/* End PBXFileReference section */

/* Begin PBXGroup section */
		AA0000030000000000000001 = {{
			isa = PBXGroup;
			children = (
				AA0000030000000000000002 /* Noctune */,
{main_group_la}				AA0000030000000000000003 /* Products */,
			);
			sourceTree = "<group>";
		}};
		AA0000030000000000000002 /* Noctune */ = {{
			isa = PBXGroup;
			children = (
				AA0000020000000000000001 /* Assets.xcassets */,
				AA0000020000000000000002 /* Info.plist */,
			);
			path = Noctune;
			sourceTree = "<group>";
		}};{la_group_def}
		AA0000030000000000000003 /* Products */ = {{
			isa = PBXGroup;
			children = (
				AA0000020000000000000003 /* Noctune.app */,
{products_la}			);
			name = Products;
			sourceTree = "<group>";
		}};
/* End PBXGroup section */

/* Begin PBXNativeTarget section */
		AA0000040000000000000001 /* Noctune */ = {{
			isa = PBXNativeTarget;
			buildConfigurationList = AA0000070000000000000002 /* Build configuration list for PBXNativeTarget "Noctune" */;
			buildPhases = (
				AA0000060000000000000001 /* Copy Prebuilt Noctune Binary & Makepad Assets */,
				AA0000050000000000000001 /* Resources */,
{app_extra_phases}			);
			buildRules = (
			);
			dependencies = (
{app_deps}			);
			name = Noctune;
			productName = Noctune;
			productReference = AA0000020000000000000003 /* Noctune.app */;
			productType = "com.apple.product-type.application";
		}};{extra_targets}
/* End PBXNativeTarget section */

/* Begin PBXProject section */
		AA0000080000000000000001 /* Project object */ = {{
			isa = PBXProject;
			attributes = {{
				BuildIndependentTargetsInParallel = 1;
				LastUpgradeCheck = 2700;
				TargetAttributes = {{
					AA0000040000000000000001 = {{
						ProvisioningStyle = Automatic;
					}};{extra_proj_attrs}
				}};
			}};
			buildConfigurationList = AA0000070000000000000001 /* Build configuration list for PBXProject "Noctune" */;
			compatibilityVersion = "Xcode 14.0";
			developmentRegion = ru;
			hasScannedForEncodings = 0;
			knownRegions = (
				ru,
				en,
			);
			mainGroup = AA0000030000000000000001;
			productRefGroup = AA0000030000000000000003 /* Products */;
			projectDirPath = "";
			projectRoot = "";
			targets = (
				AA0000040000000000000001 /* Noctune */,
{extra_proj_targets}			);
		}};
/* End PBXProject section */

/* Begin PBXResourcesBuildPhase section */
		AA0000050000000000000001 /* Resources */ = {{
			isa = PBXResourcesBuildPhase;
			buildActionMask = 2147483647;
			files = (
				AA0000010000000000000001 /* Assets.xcassets in Resources */,
			);
			runOnlyForDeploymentPostprocessing = 0;
		}};
/* End PBXResourcesBuildPhase section */

/* Begin PBXShellScriptBuildPhase section */
		AA0000060000000000000001 /* Copy Prebuilt Noctune Binary & Makepad Assets */ = {{
			isa = PBXShellScriptBuildPhase;
			alwaysOutOfDate = 1;
			buildActionMask = 2147483647;
			files = (
			);
			inputPaths = (
				"{src_bin_escaped}",
			);
			name = "Copy Prebuilt Noctune Binary & Makepad Assets";
			outputPaths = (
			);
			runOnlyForDeploymentPostprocessing = 0;
			shellPath = /bin/bash;
			shellScript = "{shell_script}";
		}};
/* End PBXShellScriptBuildPhase section */
{extra_sections}
/* Begin XCBuildConfiguration section */
		AA0000090000000000000001 /* Debug */ = {{
			isa = XCBuildConfiguration;
			buildSettings = {{
				ALWAYS_SEARCH_USER_PATHS = NO;
				CLANG_ENABLE_MODULES = YES;
				ENABLE_USER_SCRIPT_SANDBOXING = NO;
				IPHONEOS_DEPLOYMENT_TARGET = 15.0;
				SDKROOT = iphoneos;
				SUPPORTED_PLATFORMS = iphoneos;
				TARGETED_DEVICE_FAMILY = "1,2";
			}};
			name = Debug;
		}};
		AA0000090000000000000002 /* Release */ = {{
			isa = XCBuildConfiguration;
			buildSettings = {{
				ALWAYS_SEARCH_USER_PATHS = NO;
				CLANG_ENABLE_MODULES = YES;
				ENABLE_USER_SCRIPT_SANDBOXING = NO;
				IPHONEOS_DEPLOYMENT_TARGET = 15.0;
				SDKROOT = iphoneos;
				SUPPORTED_PLATFORMS = iphoneos;
				TARGETED_DEVICE_FAMILY = "1,2";
			}};
			name = Release;
		}};
		AA0000090000000000000003 /* Debug */ = {{
			isa = XCBuildConfiguration;
			buildSettings = {{
				ASSETCATALOG_COMPILER_APPICON_NAME = AppIcon;
{ent_line_app}				CODE_SIGN_STYLE = Automatic;
				CURRENT_PROJECT_VERSION = {current_project_version};
{team_line}				EXECUTABLE_NAME = "noctune-mobile";
				GENERATE_INFOPLIST_FILE = NO;
				INFOPLIST_FILE = Noctune/Info.plist;
				LD_RUNPATH_SEARCH_PATHS = ("$(inherited)", "@executable_path/Frameworks", );
				MARKETING_VERSION = {marketing_version};
				PRODUCT_BUNDLE_IDENTIFIER = "{bundle_id}";
				PRODUCT_NAME = Noctune;
				TARGETED_DEVICE_FAMILY = "1,2";
			}};
			name = Debug;
		}};
		AA0000090000000000000004 /* Release */ = {{
			isa = XCBuildConfiguration;
			buildSettings = {{
				ASSETCATALOG_COMPILER_APPICON_NAME = AppIcon;
{ent_line_app}				CODE_SIGN_STYLE = Automatic;
				CURRENT_PROJECT_VERSION = {current_project_version};
{team_line}				EXECUTABLE_NAME = "noctune-mobile";
				GENERATE_INFOPLIST_FILE = NO;
				INFOPLIST_FILE = Noctune/Info.plist;
				LD_RUNPATH_SEARCH_PATHS = ("$(inherited)", "@executable_path/Frameworks", );
				MARKETING_VERSION = {marketing_version};
				PRODUCT_BUNDLE_IDENTIFIER = "{bundle_id}";
				PRODUCT_NAME = Noctune;
				TARGETED_DEVICE_FAMILY = "1,2";
			}};
			name = Release;
		}};{extra_build_cfgs}
/* End XCBuildConfiguration section */

/* Begin XCConfigurationList section */
		AA0000070000000000000001 /* Build configuration list for PBXProject "Noctune" */ = {{
			isa = XCConfigurationList;
			buildConfigurations = (
				AA0000090000000000000001 /* Debug */,
				AA0000090000000000000002 /* Release */,
			);
			defaultConfigurationIsVisible = 0;
			defaultConfigurationName = {cfg_name};
		}};
		AA0000070000000000000002 /* Build configuration list for PBXNativeTarget "Noctune" */ = {{
			isa = XCConfigurationList;
			buildConfigurations = (
				AA0000090000000000000003 /* Debug */,
				AA0000090000000000000004 /* Release */,
			);
			defaultConfigurationIsVisible = 0;
			defaultConfigurationName = {cfg_name};
		}};{extra_cfg_lists}
/* End XCConfigurationList section */
	}};
	rootObject = AA0000080000000000000001 /* Project object */;
}}
'''
(proj_dir / "Noctune.xcodeproj/project.pbxproj").write_text(pbx)

scheme = f'''<?xml version="1.0" encoding="UTF-8"?>
<Scheme LastUpgradeVersion="2700" version="1.7">
   <BuildAction parallelizeBuildables="YES" buildImplicitDependencies="YES">
      <BuildActionEntries>
         <BuildActionEntry buildForTesting="NO" buildForRunning="YES" buildForProfiling="YES" buildForArchiving="YES" buildForAnalyzing="NO">
            <BuildableReference BuildableIdentifier="primary" BlueprintIdentifier="AA0000040000000000000001" BuildableName="Noctune.app" BlueprintName="Noctune" ReferencedContainer="container:Noctune.xcodeproj"/>
         </BuildActionEntry>
      </BuildActionEntries>
   </BuildAction>
   <LaunchAction buildConfiguration="{cfg_name}" selectedDebuggerIdentifier="Xcode.DebuggerFoundation.Debugger.LLDB" selectedLauncherIdentifier="Xcode.DebuggerFoundation.Launcher.LLDB" launchStyle="0" useCustomWorkingDirectory="NO" ignoresPersistentStateOnLaunch="NO" debugDocumentVersioning="YES" debugServiceExtension="internal" allowLocationSimulation="YES">
      <BuildableProductRunnable runnableDebuggingMode="0">
         <BuildableReference BuildableIdentifier="primary" BlueprintIdentifier="AA0000040000000000000001" BuildableName="Noctune.app" BlueprintName="Noctune" ReferencedContainer="container:Noctune.xcodeproj"/>
      </BuildableProductRunnable>
   </LaunchAction>
</Scheme>
'''
(proj_dir / "Noctune.xcodeproj/xcshareddata/xcschemes/Noctune.xcscheme").write_text(scheme)
PY
    if [[ -n "$EXPORT_LA_DIR" ]]; then
        CFG_NAME="Release"
        [[ "$PROFILE" == "debug" ]] && CFG_NAME="Debug"
        echo "==> Building & exporting Live Activity targets into $EXPORT_LA_DIR..."
        mkdir -p "$EXPORT_LA_DIR"
        DERIVED="$TMP_WORK/la-derived"
        for tgt in NoctuneLiveActivityHost NoctuneLiveActivity; do
            xcodebuild -project "$PROJ_DIR/Noctune.xcodeproj" \
                -target "$tgt" \
                -configuration "$CFG_NAME" \
                -sdk "$XCODE_SDK" \
                SYMROOT="$DERIVED/Build/Products" \
                OBJROOT="$DERIVED/Build/Intermediates" \
                CODE_SIGNING_ALLOWED=NO \
                build
        done
        PROD_DIR="$DERIVED/Build/Products/${CFG_NAME}-${XCODE_SDK}"
        rm -rf "$EXPORT_LA_DIR/NoctuneLiveActivityHost.framework" "$EXPORT_LA_DIR/NoctuneLiveActivity.appex"
        cp -R "$PROD_DIR/NoctuneLiveActivityHost.framework" "$EXPORT_LA_DIR/"
        cp -R "$PROD_DIR/NoctuneLiveActivity.appex" "$EXPORT_LA_DIR/"
        echo "==> Exported Live Activity artifacts to $EXPORT_LA_DIR (copy to ~/.local/share/noctune-ios-sdk/live-activity on Linux)."
    else
        open -a /Applications/Xcode.app "$PROJ_DIR/Noctune.xcodeproj"
        echo "Opened in Xcode: select Personal Team in Signing & Capabilities and press Cmd+R."
    fi
fi

if [[ "$DO_INSTALL" -eq 1 ]]; then
    if [[ -z "$INSTALL_DEVICE" ]]; then
        INSTALL_DEVICE="$(xcrun devicectl list devices 2>/dev/null | awk '
            /connected/ {
                for (i=1; i<=NF; i++) if ($i ~ /^[0-9A-Fa-f-]{36}$/) { print $i; exit }
            }
            /available/ && !fallback {
                for (i=1; i<=NF; i++) if ($i ~ /^[0-9A-Fa-f-]{36}$/) { fallback=$i; break }
            }
            END { if (fallback) print fallback }
        ')"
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
