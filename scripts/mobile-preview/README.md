# Mobile layout checks on Linux

Run `cargo test --manifest-path crates/noctune-mobile/Cargo.toml --lib --no-run` and export the emitted test executable as `TEST_BIN`.
Run from the repository root with a working Makepad GL backend. The ignored fixture uses sample tracks and skips authentication.

Optional env vars supported by `screens/preview.rs`:
- `NOCTUNE_TEST_INTERFACE`: `monolith` (default), `classic`, or `liquid_glass` (`liquid-glass` / `glass`)
- `NOCTUNE_TEST_REDUCE_TRANSPARENCY`: `1` / `true` to preview reduced transparency
- `NOCTUNE_TEST_ACCENT`: accent preset id from `crates/noctune-cache/src/palette.rs`

Additional `NOCTUNE_TEST_QUEUE_SCENE` fixtures in `screens/preview.rs` that do not yet have dedicated `.preview` scripts:
`search_empty`, `onboarding`, `connect`, `connect_player`, `choice`, `choice_player`, `actions`, `actions_player`, `glass_contrast`.

```bash
set -eu
: "${TEST_BIN:?Set TEST_BIN to the test executable emitted by cargo test --manifest-path crates/noctune-mobile/Cargo.toml --lib --no-run}"
preview=$(mktemp -d)
trap 'rm -rf "$preview"' EXIT
export HOME="$preview" TMPDIR="$preview" XDG_CONFIG_HOME="$preview" XDG_CACHE_HOME="$preview"
export ALSA_CONFIG_PATH="$PWD/scripts/mobile-preview/alsa-null.conf" EGL_PLATFORM=surfaceless

scenes="player lyrics library search home queue dj settings quality colors eq controls reduced studio ai timer jam stats auth"
return_scenes="player library colors quality reduced"

for iface in ${NOCTUNE_TEST_INTERFACE:-monolith classic liquid_glass}; do
    out_dir="$PWD/target/phone-preview/$iface"
    mkdir -p "$out_dir"
    for scene in $scenes; do
        NOCTUNE_TEST_INTERFACE="$iface" \
        NOCTUNE_TEST_QUEUE_SCENE="$scene" \
        MAKEPAD_HAL_BACKEND=gl \
        MAKEPAD_HIDE_WINDOWS=1 \
        LIBGL_ALWAYS_SOFTWARE=1 \
        EGL_PLATFORM=surfaceless \
        MAKEPAD_HAL_SCRIPT="$PWD/scripts/mobile-preview/$scene.preview" \
        MAKEPAD_HAL_SNAPSHOTS="$out_dir" \
        "$TEST_BIN" app::queue_screen::render_queue_preview --ignored --nocapture
    done
    for scene in $return_scenes; do
        cmp "$out_dir/$scene-320.png" "$out_dir/$scene-return.png"
    done
done
```

Check the HAL summaries for failures. Inspect menu screenshots because Makepad's UI query can omit virtual list rows.
Coordinate-based click scripts (`controls.preview`, `home.preview`, `timer.preview`) target the default `monolith` layout; run `NOCTUNE_TEST_INTERFACE=monolith` when checking interactive clicks if `classic` or `liquid_glass` layout offsets differ.
These checks cover layout, opening and dismissing menus, and clearing a submitted search. They skip live playback, network results, and Android system events.
