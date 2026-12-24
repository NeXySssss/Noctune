# Mobile layout checks on Linux

Run `cargo test --manifest-path crates/noctune-mobile/Cargo.toml --lib --no-run` and use the emitted test executable as TEST_BIN.
Run from the root with a working Makepad GL backend. The ignored fixture uses sample tracks and skips authentication.

```bash
set -eu
mkdir -p target/phone-preview
preview=$(mktemp -d)
export HOME="$preview" TMPDIR="$preview" XDG_CONFIG_HOME="$preview" XDG_CACHE_HOME="$preview"
export ALSA_CONFIG_PATH="$PWD/scripts/mobile-preview/alsa-null.conf" EGL_PLATFORM=surfaceless
for scene in player library search home queue dj settings quality colors eq controls reduced studio ai timer; do
    NOCTUNE_TEST_QUEUE_SCENE="$scene" MAKEPAD_HAL_BACKEND=gl \
    MAKEPAD_HIDE_WINDOWS=1 LIBGL_ALWAYS_SOFTWARE=1 EGL_PLATFORM=surfaceless \
    MAKEPAD_HAL_SCRIPT="$PWD/scripts/mobile-preview/$scene.preview" \
    MAKEPAD_HAL_SNAPSHOTS="$PWD/target/phone-preview" \
    "$TEST_BIN" app::queue_screen::render_queue_preview --ignored --nocapture
done
for scene in player library; do
    cmp target/phone-preview/$scene-{320,return}.png
done
```

Check the HAL summaries for failures. Inspect menu screenshots because Makepad's UI query can omit virtual list rows.
These checks cover layout, opening and dismissing menus and clearing a submitted search. They skip live playback, network results and Android system events.
