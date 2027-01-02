#!/usr/bin/env bash
set -euo pipefail

# Noctune Native iOS Cross-Builder for Linux (Clang + ld64.lld + iPhoneOS.sdk + plumesign)
# Builds, packages, signs (via plumesign / free Apple ID), and installs Noctune-iOS.ipa directly from Linux — NO Mac required!
#
# Usage:
#   ./scripts/build-ios-linux.sh                        # Build release aarch64-apple-ios IPA -> dist/Noctune-iOS.ipa
#   ./scripts/build-ios-linux.sh --install              # Build IPA, sign with plumesign (free Apple ID), and install to connected iPhone
#   ./scripts/build-ios-linux.sh --install --skip-build # Sign & install existing dist/Noctune-iOS.ipa without rebuilding
#   ./scripts/build-ios-linux.sh --install --launch     # Same + launch Noctune on iPhone
#   ./scripts/build-ios-linux.sh --anisette <URL>       # Override Anisette v3 server URL (or set PLUME_ANISETTE_URL)
#   ./scripts/build-ios-linux.sh --signer <plumesign|xtool> # Choose Linux signer (default: plumesign)
#   ./scripts/build-ios-linux.sh --debug                # Build debug profile (faster compile)
#   ./scripts/build-ios-linux.sh --bundle-id <ID>       # Custom CFBundleIdentifier (default: ru.nexys.noctune.ios)
#   ./scripts/build-ios-linux.sh --out <PATH>           # Custom output .ipa path (default: dist/Noctune-iOS.ipa)
#   ./scripts/build-ios-linux.sh --live-activity-dir <DIR> # Bundle prebuilt NoctuneLiveActivityHost.framework + NoctuneLiveActivity.appex
#   ./scripts/build-ios-linux.sh --udid <UDID>          # Target specific iOS device UDID
#   ./scripts/build-ios-linux.sh --sdk-root <DIR>       # Override SDK cache dir (default: ~/.local/share/noctune-ios-sdk)
#   ./scripts/build-ios-linux.sh -h | --help            # Show this help

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"

SDK_ROOT="${NOCTUNE_IOS_SDK_ROOT:-$HOME/.local/share/noctune-ios-sdk}"
IOS_DEPLOYMENT_TARGET="15.0"
APP_NAME="Noctune"
BIN_NAME="noctune-mobile"
BUNDLE_ID="ru.nexys.noctune.ios"
BUNDLE_ID_EXPLICIT=0
PROFILE="release"
DO_INSTALL=0
DO_LAUNCH=0
SKIP_BUILD=0
SIGNER="plumesign"
ANISETTE_URL="${PLUME_ANISETTE_URL:-}"
UDID=""
LIVE_ACTIVITY_DIR=""
OUT_IPA="${ROOT}/dist/Noctune-iOS.ipa"

usage() {
    sed -n '4,20p' "$0" | sed 's/^# \{0,1\}//'
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --install)
            DO_INSTALL=1
            shift
            ;;
        --launch)
            DO_LAUNCH=1
            shift
            ;;
        --skip-build)
            SKIP_BUILD=1
            shift
            ;;
        --signer)
            SIGNER="${2:?--signer requires plumesign or xtool}"
            shift 2
            ;;
        --anisette)
            ANISETTE_URL="${2:?--anisette requires a URL}"
            shift 2
            ;;
        --udid)
            UDID="${2:?--udid requires a device UDID}"
            shift 2
            ;;
        --debug)
            PROFILE="debug"
            shift
            ;;
        --bundle-id)
            BUNDLE_ID="${2:?--bundle-id requires a bundle identifier}"
            BUNDLE_ID_EXPLICIT=1
            shift 2
            ;;
        --out)
            OUT_IPA="${2:?--out requires a path}"
            shift 2
            ;;
        --live-activity-dir)
            LIVE_ACTIVITY_DIR="${2:?--live-activity-dir requires a directory}"
            shift 2
            ;;
        --sdk-root)
            SDK_ROOT="${2:?--sdk-root requires a directory}"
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

SDK_DIR="$SDK_ROOT/iPhoneOS.sdk"
RT_LIB="$SDK_ROOT/libclang_rt.ios.a"
ASSETS_CAR="$SDK_ROOT/assets/Assets.car"
SDK_META="$SDK_ROOT/assets/sdk-meta.json"
BIN_DIR="$SDK_ROOT/bin"

mkdir -p "$(dirname "$OUT_IPA")"
OUT_IPA="$(cd "$(dirname "$OUT_IPA")" && pwd)/$(basename "$OUT_IPA")"

if [[ "$SKIP_BUILD" -eq 0 ]]; then
if [[ "$SDK_DIR" == *" "* ]]; then
    echo "ERROR: SDK_ROOT/iPhoneOS.sdk path must not contain spaces (cc-rs/bindgen split CFLAGS on whitespace): $SDK_DIR" >&2
    exit 1
fi
if [[ ! -d "$SDK_DIR/System/Library/Frameworks/UIKit.framework" ]]; then
    echo "ERROR: iPhoneOS.sdk not found at $SDK_DIR" >&2
    echo "Copy iPhoneOS.sdk from Xcode into $SDK_DIR first." >&2
    exit 1
fi
if [[ ! -f "$RT_LIB" ]]; then
    echo "ERROR: libclang_rt.ios.a not found at $RT_LIB" >&2
    exit 1
fi

for cmd in cargo rustup clang clang++ ld64.lld llvm-ar llvm-ranlib python3; do
    if ! command -v "$cmd" >/dev/null 2>&1; then
        echo "ERROR: Required tool not found: $cmd" >&2
        exit 1
    fi
done

TARGET_TRIPLE="aarch64-apple-ios"
if ! rustup target list --installed | grep -qx "$TARGET_TRIPLE"; then
    echo "==> Installing Rust target: $TARGET_TRIPLE"
    rustup target add "$TARGET_TRIPLE"
fi

# Create/refresh tiny clang + ld64.lld wrappers for aarch64-apple-ios
mkdir -p "$BIN_DIR"

cat > "$BIN_DIR/ios-cc" <<'EOF'
#!/usr/bin/env bash
exec clang --target="arm64-apple-ios${IPHONEOS_DEPLOYMENT_TARGET:-15.0}" -isysroot "$NOCTUNE_IOS_SDK" -Wno-unused-command-line-argument "$@"
EOF

cat > "$BIN_DIR/ios-cxx" <<'EOF'
#!/usr/bin/env bash
exec clang++ --target="arm64-apple-ios${IPHONEOS_DEPLOYMENT_TARGET:-15.0}" -isysroot "$NOCTUNE_IOS_SDK" -stdlib=libc++ -Wno-unused-command-line-argument "$@"
EOF

cat > "$BIN_DIR/ios-ld" <<'EOF'
#!/usr/bin/env bash
exec ld64.lld "$@" "$NOCTUNE_IOS_RT"
EOF

cat > "$BIN_DIR/ios-ar" <<'EOF'
#!/usr/bin/env bash
exec llvm-ar "$@"
EOF

cat > "$BIN_DIR/ios-ranlib" <<'EOF'
#!/usr/bin/env bash
exec llvm-ranlib "$@"
EOF

chmod +x "$BIN_DIR/ios-cc" "$BIN_DIR/ios-cxx" "$BIN_DIR/ios-ld" "$BIN_DIR/ios-ar" "$BIN_DIR/ios-ranlib"

TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target/apple-linux}"
CARGO_FLAGS=(build --manifest-path "$ROOT/crates/noctune-mobile/Cargo.toml" -p noctune-mobile --bin "$BIN_NAME" --target "$TARGET_TRIPLE" --target-dir "$TARGET_DIR")
if [[ "$PROFILE" == "release" ]]; then
    CARGO_FLAGS+=(--release)
fi

echo "==> Cross-compiling $BIN_NAME ($TARGET_TRIPLE, $PROFILE) on Linux with Clang + ld64.lld..."
(
    cd "$ROOT"
    export NOCTUNE_IOS_SDK="$SDK_DIR"
    export NOCTUNE_IOS_RT="$RT_LIB"
    export SDKROOT="$SDK_DIR"
    export IPHONEOS_DEPLOYMENT_TARGET="$IOS_DEPLOYMENT_TARGET"
    export CC_aarch64_apple_ios="$BIN_DIR/ios-cc"
    export CXX_aarch64_apple_ios="$BIN_DIR/ios-cxx"
    export AR_aarch64_apple_ios="$BIN_DIR/ios-ar"
    export RANLIB_aarch64_apple_ios="$BIN_DIR/ios-ranlib"
    export CARGO_TARGET_AARCH64_APPLE_IOS_LINKER="$BIN_DIR/ios-ld"
    export CFLAGS_aarch64_apple_ios="--target=arm64-apple-ios${IOS_DEPLOYMENT_TARGET} -isysroot ${SDK_DIR}"
    export CXXFLAGS_aarch64_apple_ios="--target=arm64-apple-ios${IOS_DEPLOYMENT_TARGET} -isysroot ${SDK_DIR} -stdlib=libc++"
    export BINDGEN_EXTRA_CLANG_ARGS_aarch64_apple_ios="--target=arm64-apple-ios${IOS_DEPLOYMENT_TARGET} -isysroot ${SDK_DIR}"
    export AWS_LC_SYS_CMAKE_BUILDER=1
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
import json, shutil, subprocess, sys
from pathlib import Path

root = Path(sys.argv[1])
bin_path = Path(sys.argv[2])
app_dir = Path(sys.argv[3])
target_triple = sys.argv[4]

FONT_EXTS = {".ttf", ".otf", ".ttc", ".woff", ".woff2"}

data = bin_path.read_bytes()
marker = b"format=makepad.font-assets.v1\n"
allowed_fonts = set()
pos = 0
while True:
    idx = data.find(marker, pos)
    if idx < 0:
        break
    chunk = data[idx : idx + 16384]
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

# Copy precompiled Assets.car + loose fallback icons
if [[ -f "$ASSETS_CAR" ]]; then
    cp "$ASSETS_CAR" "$APP_DIR/Assets.car"
else
    echo "WARNING: Precompiled Assets.car not found at $ASSETS_CAR; IPA will lack compiled asset catalog." >&2
fi
ICONSET="$ROOT/crates/noctune-mobile/packaging/ios/icons/Assets.xcassets/AppIcon.appiconset"
[[ -f "$ICONSET/AppIcon120x120.png" ]] && cp "$ICONSET/AppIcon120x120.png" "$APP_DIR/AppIcon60x60@2x.png"
[[ -f "$ICONSET/AppIcon180x180.png" ]] && cp "$ICONSET/AppIcon180x180.png" "$APP_DIR/AppIcon60x60@3x.png"
[[ -f "$ICONSET/AppIcon152x152.png" ]] && cp "$ICONSET/AppIcon152x152.png" "$APP_DIR/AppIcon76x76@2x~ipad.png"
[[ -f "$ICONSET/AppIcon167x167.png" ]] && cp "$ICONSET/AppIcon167x167.png" "$APP_DIR/AppIcon83.5x83.5@2x~ipad.png"

# Assemble final Info.plist (XML) with SDK metadata + CFBundleIcons
python3 - "$ROOT/crates/noctune-mobile/packaging/ios/Info.plist" "$SDK_META" "$APP_DIR/Info.plist" "$BUNDLE_ID" "$BIN_NAME" <<'PY'
import json, os, plistlib, sys
src_plist, sdk_meta_path, dst_plist, bundle_id, exe_name = sys.argv[1:]
with open(src_plist, "rb") as f:
    d = plistlib.load(f)
if os.path.isfile(sdk_meta_path):
    with open(sdk_meta_path, "r") as f:
        meta = json.load(f)
    for k, v in meta.items():
        if k not in d:
            d[k] = v
else:
    print(f"WARNING: SDK metadata not found at {sdk_meta_path}; Info.plist will omit CFBundleIcons/DTSDK* keys.", file=sys.stderr)
d["CFBundleIdentifier"] = bundle_id
d["CFBundleExecutable"] = exe_name
d["CFBundleInfoDictionaryVersion"] = "6.0"
d["CFBundleSupportedPlatforms"] = ["iPhoneOS"]
with open(dst_plist, "wb") as f:
    plistlib.dump(d, f, fmt=plistlib.FMT_XML)
PY

# Optional: stage prebuilt macOS Swift Live Activity host framework & WidgetKit extension
LA_STAGE_DIR="$LIVE_ACTIVITY_DIR"
if [[ -z "$LA_STAGE_DIR" && -d "$SDK_ROOT/live-activity" ]]; then
    LA_STAGE_DIR="$SDK_ROOT/live-activity"
fi
if [[ -n "$LA_STAGE_DIR" && -d "$LA_STAGE_DIR/NoctuneLiveActivityHost.framework" && -d "$LA_STAGE_DIR/NoctuneLiveActivity.appex" ]]; then
    echo "==> Bundling prebuilt Live Activities from $LA_STAGE_DIR..."
    mkdir -p "$APP_DIR/Frameworks" "$APP_DIR/PlugIns"
    rm -rf "$APP_DIR/Frameworks/NoctuneLiveActivityHost.framework" "$APP_DIR/PlugIns/NoctuneLiveActivity.appex"
    cp -R "$LA_STAGE_DIR/NoctuneLiveActivityHost.framework" "$APP_DIR/Frameworks/"
    cp -R "$LA_STAGE_DIR/NoctuneLiveActivity.appex" "$APP_DIR/PlugIns/"
    rm -rf "$APP_DIR/Frameworks/NoctuneLiveActivityHost.framework/_CodeSignature"
    rm -rf "$APP_DIR/PlugIns/NoctuneLiveActivity.appex/_CodeSignature"
    python3 - "$APP_DIR/Info.plist" "$APP_DIR/PlugIns/NoctuneLiveActivity.appex/Info.plist" "$APP_DIR/Frameworks/NoctuneLiveActivityHost.framework/Info.plist" "$BUNDLE_ID" <<'PY'
import os, plistlib, sys
app_plist, ext_plist, host_plist, bundle_id = sys.argv[1:]
with open(app_plist, "rb") as f:
    app_d = plistlib.load(f)
if os.path.isfile(ext_plist):
    with open(ext_plist, "rb") as f:
        ext_d = plistlib.load(f)
    ext_d["CFBundleIdentifier"] = f"{bundle_id}.LiveActivity"
    if "CFBundleShortVersionString" in app_d:
        ext_d["CFBundleShortVersionString"] = app_d["CFBundleShortVersionString"]
    if "CFBundleVersion" in app_d:
        ext_d["CFBundleVersion"] = app_d["CFBundleVersion"]
    with open(ext_plist, "wb") as f:
        plistlib.dump(ext_d, f, fmt=plistlib.FMT_XML)
if os.path.isfile(host_plist):
    with open(host_plist, "rb") as f:
        host_d = plistlib.load(f)
    if "CFBundleShortVersionString" in app_d:
        host_d["CFBundleShortVersionString"] = app_d["CFBundleShortVersionString"]
    if "CFBundleVersion" in app_d:
        host_d["CFBundleVersion"] = app_d["CFBundleVersion"]
    with open(host_plist, "wb") as f:
        plistlib.dump(host_d, f, fmt=plistlib.FMT_XML)
PY
    [[ -f "$APP_DIR/Frameworks/NoctuneLiveActivityHost.framework/NoctuneLiveActivityHost" ]] && \
        chmod 755 "$APP_DIR/Frameworks/NoctuneLiveActivityHost.framework/NoctuneLiveActivityHost"
    [[ -f "$APP_DIR/PlugIns/NoctuneLiveActivity.appex/NoctuneLiveActivity" ]] && \
        chmod 755 "$APP_DIR/PlugIns/NoctuneLiveActivity.appex/NoctuneLiveActivity"
else
    echo "    NOTE: Live Activities Swift targets (.framework/.appex) not bundled (build them on macOS via './scripts/build-ios-ipa.sh --xcode' or '--export-live-activity <dir>')."
fi

# Package .ipa (Payload/Noctune.app) preserving Unix file modes (0755 on executable)
rm -f "$OUT_IPA"
echo "==> Packing IPA: $OUT_IPA"
python3 - "$APP_DIR" "$OUT_IPA" "$APP_NAME" <<'PY'
import os, stat, sys, zipfile
from pathlib import Path

app_dir = Path(sys.argv[1])
out_ipa = Path(sys.argv[2])
app_name = sys.argv[3]

with zipfile.ZipFile(out_ipa, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=6) as zf:
    for root_s, dirs, files in os.walk(app_dir, followlinks=False):
        root_p = Path(root_s)
        dirs.sort()
        files.sort()
        rel_dir = root_p.relative_to(app_dir)
        arc_dir = (Path("Payload") / f"{app_name}.app" / rel_dir).as_posix().rstrip("/") + "/"
        zi = zipfile.ZipInfo(arc_dir)
        zi.create_system = 3
        zi.external_attr = (stat.S_IFDIR | 0o755) << 16
        zf.writestr(zi, b"")
        for dname in dirs:
            dpath = root_p / dname
            if dpath.is_symlink():
                arc = (Path("Payload") / f"{app_name}.app" / dpath.relative_to(app_dir)).as_posix()
                target = os.readlink(dpath).encode("utf-8")
                zi = zipfile.ZipInfo(arc)
                zi.create_system = 3
                zi.compress_type = zipfile.ZIP_STORED
                zi.external_attr = (stat.S_IFLNK | 0o777) << 16
                zf.writestr(zi, target)
        for fname in files:
            fpath = root_p / fname
            arc = (Path("Payload") / f"{app_name}.app" / fpath.relative_to(app_dir)).as_posix()
            if fpath.is_symlink():
                target = os.readlink(fpath).encode("utf-8")
                zi = zipfile.ZipInfo(arc)
                zi.create_system = 3
                zi.compress_type = zipfile.ZIP_STORED
                zi.external_attr = (stat.S_IFLNK | 0o777) << 16
                zf.writestr(zi, target)
            else:
                st = fpath.lstat()
                zi = zipfile.ZipInfo(arc)
                zi.create_system = 3
                zi.compress_type = zipfile.ZIP_DEFLATED
                zi.external_attr = (st.st_mode & 0xFFFF) << 16
                zf.writestr(zi, fpath.read_bytes())
PY

SIZE_MB="$(du -sh --apparent-size "$OUT_IPA" | awk '{print $1}')"
echo ""
echo "DONE (Linux cross-build): $OUT_IPA ($SIZE_MB)"
echo "  Bundle ID: $BUNDLE_ID"
echo "  Target:    $TARGET_TRIPLE ($PROFILE)"
else
    if [[ ! -f "$OUT_IPA" ]]; then
        echo "ERROR: --skip-build requested, but IPA not found at $OUT_IPA" >&2
        exit 1
    fi
    echo "==> Skipping build, using existing IPA: $OUT_IPA"
fi

if [[ "$DO_INSTALL" -eq 1 ]]; then
    case "$SIGNER" in
        plumesign)
            if ! command -v plumesign >/dev/null 2>&1; then
                echo "ERROR: plumesign not found in PATH (~/.local/bin/plumesign)." >&2
                exit 1
            fi
            PLUME_ARGS=(
                sign
                --package "$OUT_IPA"
                --apple-id
                --custom-identifier "$BUNDLE_ID"
                --register-and-install
            )
            if [[ -n "$UDID" ]]; then
                PLUME_ARGS+=(--udid "$UDID")
            fi
            if [[ -n "$ANISETTE_URL" ]]; then
                export PLUME_ANISETTE_URL="$ANISETTE_URL"
            fi
            echo "==> Signing & installing onto iPhone via plumesign (Bundle ID: $BUNDLE_ID)..."
            plumesign "${PLUME_ARGS[@]}"
            ;;
        xtool)
            if ! command -v xtool >/dev/null 2>&1; then
                echo "ERROR: xtool not found in PATH (~/.local/bin/xtool)." >&2
                exit 1
            fi
            if [[ "$SKIP_BUILD" -eq 1 && "$BUNDLE_ID_EXPLICIT" -eq 1 ]]; then
                echo "ERROR: --signer xtool cannot override --bundle-id when --skip-build is used. Drop --skip-build or use --signer plumesign." >&2
                exit 1
            fi
            if [[ "$SKIP_BUILD" -eq 1 && "$BUNDLE_ID_EXPLICIT" -eq 0 ]]; then
                IPA_BUNDLE_ID="$(python3 - "$OUT_IPA" <<'PY'
import plistlib, sys, zipfile
with zipfile.ZipFile(sys.argv[1], "r") as zf:
    for name in zf.namelist():
        if name.startswith("Payload/") and name.count("/") == 2 and name.endswith("/Info.plist"):
            print(plistlib.loads(zf.read(name)).get("CFBundleIdentifier", ""))
            break
PY
                )"
                if [[ -n "$IPA_BUNDLE_ID" ]]; then
                    BUNDLE_ID="$IPA_BUNDLE_ID"
                fi
            fi
            XTOOL_ARGS=()
            if [[ -n "$UDID" ]]; then
                XTOOL_ARGS+=(--udid "$UDID")
            fi
            echo "==> Signing & installing onto iPhone via xtool..."
            xtool install "${XTOOL_ARGS[@]}" "$OUT_IPA"
            ;;
        *)
            echo "ERROR: Unsupported --signer '$SIGNER' (expected: plumesign or xtool)" >&2
            exit 2
            ;;
    esac

    if [[ "$DO_LAUNCH" -eq 1 ]]; then
        if command -v xtool >/dev/null 2>&1; then
            XTOOL_ARGS=()
            if [[ -n "$UDID" ]]; then
                XTOOL_ARGS+=(--udid "$UDID")
            fi
            echo "==> Launching $BUNDLE_ID..."
            if ! xtool launch "${XTOOL_ARGS[@]}" "$BUNDLE_ID" 2>/dev/null; then
                echo "NOTE: Installed successfully; tap Noctune on iPhone to launch (iOS 17+ disables legacy lockdownd debugserver launch)."
            fi
        else
            echo "NOTE: Installed successfully; tap Noctune on iPhone to launch (install xtool for CLI auto-launch)."
        fi
    fi
fi
