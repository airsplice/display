# airsplice-display

Shows video sources full screen on the monitors you choose: OMT senders on
the network, and Syphon (macOS) or Spout (Windows) apps on the same
computer, such as
[airsplice-player](https://github.com/airsplice/player)'s sharing outputs.
Each monitor shows its own source, and one source's sound can play on an
audio device. Built on GPUI with a Zed-style UI, like the player, for
macOS, Linux (including the Raspberry Pi 5) and Windows.

```sh
cargo run --release
```

Building needs airsplice-player checked out beside this repository: the
protocols live in its shared crates.

## Using it

The sources found are listed down the left, with a dot that lights while
one is being received:

| Source | Found |
|---|---|
| OMT | senders on the network, by DNS-SD, listed as `HOSTNAME (Name)` |
| Syphon (macOS) | apps on this Mac sharing a picture, as `App - Name` |
| Spout (Windows) | apps on this PC sharing a picture, by sender name |

Each connected monitor has a card: pick its source from the menu under the
preview, or None. While a monitor has a source, the picture is full screen
on it, black around a picture of another shape. A monitor showing the
controls is covered too; pick None there to see them again. Choices are
kept by each monitor's id, so a monitor that is unplugged and plugged back
in shows its source again, and a source that goes away (a sender quitting)
comes back by itself when it returns. The display icon in the title bar
switches all outputs off and on (Cmd-Shift-F, or Ctrl-Shift-F).

**Sound from**, in the status bar, plays one source's sound (OMT carries
sound; Syphon and Spout do not) on the system default output or a chosen
device. It plays a little behind arrival, about 60 ms, to ride out the
network, and never more than a quarter of a second behind.

What you choose is kept between launches in `airsplice-display/session.json`
in the platform's config folder.

## Known limitations

- No NDI® yet.
- Spout has been type-checked for Windows but not run.
- Syphon and OMT have been tested against the player's own senders and the
  protocol, not yet with other apps' by eye.
- Sound is resampled simply (linear), which is fine for monitoring.

## Development

How to build, the checks to run before a push, and how the code is laid
out are in [docs/development.md](docs/development.md) and
[docs/architecture.md](docs/architecture.md).
