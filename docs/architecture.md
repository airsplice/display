# Architecture

airsplice-display is one crate, the app and its library. The protocols are
the shared crates in airsplice-player (`crates/omt`, `crates/syphon`,
`crates/spout`), used by path, so the player's senders and this app's
receivers are one implementation.

## Layers

| Layer | Path | What it is |
|---|---|---|
| source | `src/source/` | The catalog of sources found, and feeds receiving them. Knows nothing of windows. |
| sound | `src/sound.rs` | One source's sound on an audio device: a short queue, resampled to the device. |
| session | `src/session.rs` | What is kept between launches. |
| show | `src/show.rs` | The `display` section of `.airsplice` show files, and finding a show's monitors among those connected. |
| ui | `src/ui/` | The controls window, the output windows, theme, icons and widgets. |

`source` and `sound` never depend on `ui`.

## Threads

| Thread | Does |
|---|---|
| UI (main) | Every view. A ticker every 16 ms takes each feed's newest picture into an image, and every 750 ms lists the sources again, opens and closes feeds and output windows. Syphon's announcements arrive here too, on the main run loop. |
| omt-discovery | Browses DNS-SD for OMT senders. |
| omt-video, omt-audio | One pair per OMT feed: each connection reads frames; video is decoded from VMX to BGRA there. Each reconnects once a second when it drops. |
| syphon-client | One per Syphon feed: its message port; each new frame is copied from the server's surface. |
| spout-receive | One per Spout feed: polls the sender's frame counter and copies new frames out. |
| audio callback | cpal: plays from the sound queue. |

## How a picture reaches a monitor

A feed's receiver hands each decoded picture to the feed's shared slot,
numbered. On the tick, `Station::take_pictures` turns a slot whose number
has changed into one GPUI image per source, however many monitors show it.
The controls' preview and every output window showing that source draw the
same image; each window frees its own copy when the picture changes.

## The UI

`Station` (`src/ui/station.rs`) is the window's view and holds the state:
the catalog and its listings, the feeds, the images, the routes (display
id to source id), the output windows, the sound source and device, and the
open dropdown. Output windows (`src/ui/output.rs`) read the station for
their display's picture.

Rendering is in `src/ui/view/`: the title and status bars in `mod.rs`
(with the dropdown used throughout), the sources list in `sources.rs`, and
the display cards in `displays.rs`.

The theme, icons and widgets are copies of airsplice-player's and
airsplice-lighting's; change them together.

## Module map

| Path | Contents |
|---|---|
| `src/main.rs` | the app: menus, the controls window, quitting |
| `src/source/mod.rs` | source ids, the catalog, feeds |
| `src/source/omt.rs`, `syphon.rs`, `spout.rs` | a feed for each kind, on the shared crates |
| `src/sound.rs` | sound out |
| `src/session.rs` | the saved session |
| `src/ui/station.rs` | the window's view and state |
| `src/ui/output.rs` | output windows |
| `src/ui/view/` | rendering |
| `src/ui/tests.rs` | the window's tests |
