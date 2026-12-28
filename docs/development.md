# Development

See [architecture.md](architecture.md) for how the code is laid out.

The protocol crates, the packaging code (`airsplice-package`, which
`xtask` calls) and the patched GPUI are in
[airsplice-common](https://github.com/airsplice/common), which Cargo fetches
by the branch or tag in `Cargo.toml`. Nothing needs checking out beside this
repository to build. That repository's README says how to change a crate
there and this tool together.

## Commands

```sh
cargo test                  # tests on this machine
cargo clippy --all-targets  # lints
```

Linux (and the Pi's ARM64) is built and tested in a Docker image that is
built from the airsplice-player repository, not this one: this repository
has no Dockerfile. Build the image there first (`cargo xtask linux`, run in
airsplice-player; it is tagged `airsplice-player-linux`). Then mount this
repository in it:

```sh
cd ..   # the folder holding this repository
docker run --rm -v "$PWD/display:/work/display" \
  -v airsplice-display-linux-target:/target -e CARGO_TARGET_DIR=/target \
  -e CARGO_PROFILE_DEV_DEBUG=0 -w /work/display \
  airsplice-player-linux sh -c "cargo clippy --all-targets -- -D warnings && cargo test"
```

The Rust version in `rust-toolchain.toml` should match the one in that
repository's `xtask/linux.Dockerfile`. Without the image, `cargo test` and
`cargo clippy` work on any Linux with GPUI's usual system libraries.

`[patch.crates-io]` takes three crates from airsplice-common's `vendor`
folder: GPUI, patched to draw 4:2:0 video on the GPU on Linux (see
`vendor/gpui/PATCHED.md` there), `blade-graphics`, which that GPUI needs,
and `xattr`, which GPUI pulls in and which no longer builds on Linux with
current libc. Every Airsplice tool is built on the same patched GPUI.

## Icons and packages

The icon is `assets/icon.svg`. `cargo xtask icons` draws the two icons the
build uses from it, committed beside it: `icon.png`, the Dock icon when
run with `cargo run` on macOS, and `icon.ico`, which `build.rs` embeds in
the Windows exe with the title. Rerun it after changing the SVG.

On macOS `cargo run` goes through `xtask/macos-run.sh` (the runner in
`.cargo/config.toml`), which starts the app from a bare bundle beside the
binary so the menu bar and Dock say "Airsplice Display".
`cargo xtask bundle` builds a release and packages it in `target/bundle`:
`Airsplice Display.app` on macOS (signed for this Mac only), and on Linux a `bin`
and `share` tree with the desktop entry and icons, to copy into `~/.local`
or `/usr/local`.

## Gates before a push

All of these pass on the tree being pushed, run after the last edit:

```sh
cargo test
cargo clippy --all-targets -- -D warnings
# the Docker command above
```

A change to the shared crates runs airsplice-common's gates too.

## What the tests cover

- Models without a window: source ids, feeds, OMT's planes made into
  4:2:0 for the GPU (sizes, rows, chroma, the colour matrix against the
  CPU conversion, alpha), the output plan,
  the sound queue (start delay, resampling, trimming), the device opened
  on its own thread, the session.
- The engine on GPUI's test platform with no window
  (`src/engine/tests.rs`): routes opening and closing feeds as sources
  come and go, a feed stuck connecting closing without holding it up, a
  sound device slow to open, audio devices slow to list, the session kept and read back, read off
  the UI thread at launch and set aside when it cannot be read, a show
  opened and saved, saves waiting on another tool and running in order.
- The window, on GPUI's test platform (`src/ui/tests.rs`): a real OMT
  sender on a test port as the source, picked for the test display; its
  picture reaching the output window as the very buffer the receiver made
  (or, on Linux, as planes when it is opaque), and the old picture being
  freed; the outputs switch; a source that is not found offered in the
  menu; a show file opened and saved with the keyboard; the notice about
  a session set aside.
- The protocols are tested in their crates in airsplice-common, including
  the Syphon client against the server (`crates/syphon/tests/protocol.rs`)
  and the OMT receiver against the sender.

Tests use their own ports (46400 and up), never OMT's 6400 range.

## Conventions

As in airsplice-player: no em dashes in anything a user reads, terse UI
copy, never `cargo fmt`, and commit only when asked.
