# airsplice-display

Shows video sources full screen on the monitors you choose: OMT senders on
the network, and Syphon (macOS) or Spout (Windows) apps on the same
computer, such as
[airsplice-player](https://github.com/airsplice/player)'s sharing outputs.
Each monitor shows its own source, and one source's sound can play on an
audio device. Built on GPUI with a dark, GPU-rendered UI, like the player, for
macOS, Linux (including the Raspberry Pi 5) and Windows.

```sh
cargo run --release
```

The protocols come from [airsplice-common](https://github.com/airsplice/common), which Cargo fetches.

## Using it

The sources found are listed down the left, with a dot that lights while
one is being received:

| Source | Found |
|---|---|
| OMT | senders on the network, by DNS-SD, listed as `HOSTNAME (Name)` |
| Syphon (macOS) | apps on this Mac sharing a picture, as `App - Name` |
| Spout (Windows) | apps on this PC sharing a picture, by sender name |

Two Syphon servers that describe themselves alike (two copies of one app
with the same name) are told apart as `App - Name` and `App - Name 2`, in
the order of their Syphon UUIDs. A server's UUID is made when it starts, so
that order can change between launches, and a saved route to the second
one can then show the other. Give servers of the same app different names
(most apps allow it) to keep routes to them safe. A single server, or ones
with different names, are not affected. A fix needs a Syphon identity that
survives a server restarting, which the Syphon directory in
airsplice-common does not expose today.

Each connected monitor has a card: pick its source from the menu under the
preview, or None. While a monitor has a source, the picture is full screen
on it, black around a picture of another shape. A monitor showing the
controls is covered too; pick None there to see them again. Choices are
kept by each monitor's id, so a monitor that is unplugged and plugged back
in shows its source again, and a source that goes away (a sender quitting)
comes back by itself when it returns. The display icon in the title bar
switches all outputs off and on (Cmd-Shift-F, or Ctrl-Shift-F).

Pictures are received and decoded off the window's thread, and are not
copied on it: each output window takes the newest picture at its display's
refresh, so 50 and 60 pictures a second are shown at the screen's pace, and
redraws only when the picture changed. The small previews on the cards
update ten times a second. Closing a source, or saving what you chose, never
holds the windows up.

**Sound from**, in the status bar, plays one source's sound (OMT carries
sound; Syphon and Spout do not) on the system default output or a chosen
device. It plays a little behind arrival, about 60 ms, to ride out the
network, and never more than a quarter of a second behind.

What you choose is kept between launches in `airsplice-display/session.json`
in the platform's config folder. It is read just after the window opens;
anything you choose before it has been read wins over it. If that file
cannot be read, or a newer
version of the app wrote it, it is not used and not written over: it is
renamed `session.rejected.json` beside it (`session.rejected-2.json` if that
name is taken), the app starts with nothing chosen, and a line above the
status bar says so until you click it.

## Show files

File > Save (Cmd-S, or Ctrl-S) writes which source each monitor shows,
the sound source and the outputs' switch to an `.airsplice` file, under
`display`; Open (Cmd-O) puts them back, and Save As picks a new file. The
show's name follows the app's in the title bar, with Edited after it while
there are changes not yet saved. Saving happens in the background, so the
outputs and the window carry on while it does; if another Airsplice tool
has the file locked for 5 seconds, the save gives up with a note in the
status bar and the show stays Edited.

A monitor is saved as it is listed ("Main display", "Display 2") and by
its id on this computer. Opened, it is found by its id, else by how it is
listed, so a show moves to another computer with its monitors in the same
order; monitors in the show that are not connected are kept in the file,
and the status bar says how many. The audio device is this computer's and
is not in the show.

**One file for the whole show.** Every Airsplice tool reads and writes
`.airsplice` files: the player's playlist under `player`, the graphics
project under `graphics`, the lighting show under `lighting` and these
monitors under `display`. Each tool opens its own section and keeps the
others (and any key it does not know) when it saves, so one file carries
the whole show and can be opened in every tool. The file and each section
have a `version`; a section from a newer version is refused rather than
misread, and a file without monitors in it is not opened. The format is
described in [docs/file-format.md](docs/file-format.md).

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
