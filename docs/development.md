# Development

See [architecture.md](architecture.md) for how the code is laid out.

The player repository must be checked out beside this one, as `player`:
the protocol crates are used from it by path.

## Commands

```sh
cargo test                  # tests on this machine
cargo clippy --all-targets  # lints
```

Linux (and the Pi's ARM64) in airsplice-player's Docker image, with both
repositories mounted side by side:

```sh
cd ..   # the folder holding both repositories
docker run --rm -v "$PWD/player:/work/player" \
  -v "$PWD/display:/work/display" \
  -v airsplice-display-linux-target:/target -e CARGO_TARGET_DIR=/target \
  -e CARGO_PROFILE_DEV_DEBUG=0 -w /work/display \
  airsplice-player-linux sh -c "cargo clippy --all-targets -- -D warnings && cargo test"
```

(`cargo xtask linux` in airsplice-player builds that image.)

`xattr`, which GPUI pulls in, no longer builds on Linux with current libc;
`[patch.crates-io]` uses airsplice-player's patched copy
(`../player/vendor/xattr`).

## Gates before a push

All of these pass on the tree being pushed, run after the last edit:

```sh
cargo test
cargo clippy --all-targets -- -D warnings
# the Docker command above
```

A change to the shared crates runs airsplice-player's gates too.

## What the tests cover

- Models without a window: source ids, feeds, the output plan, the sound
  queue (start delay, resampling, trimming), the session.
- The window, on GPUI's test platform (`src/ui/tests.rs`): a real OMT
  sender on a test port as the source, picked for the test display; its
  picture reaching the output window; the route saved; the outputs switch;
  a source that is not found keeping its route.
- The protocols are tested in their crates in airsplice-player, including
  the Syphon client against the server (`crates/syphon/tests/protocol.rs`)
  and the OMT receiver against the sender.

Tests use their own ports (46400 and up), never OMT's 6400 range.

## Conventions

As in airsplice-player: no em dashes in anything a user reads, terse UI
copy, never `cargo fmt`, and commit only when asked.
