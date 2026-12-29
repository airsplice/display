# Architecture

airsplice-display is one crate, the app and its library. The protocols are
the shared crates in airsplice-common (`crates/omt`, `crates/syphon`,
`crates/spout`), taken from that repository by branch or tag, so the
player's senders and this app's receivers are one implementation. GPUI is
airsplice-common's patched copy (`vendor/gpui`), as in every Airsplice
tool.

## Layers

| Layer | Path | What it is |
|---|---|---|
| source | `src/source/` | The catalog of sources found, and feeds receiving them. Knows nothing of windows. |
| sound | `src/sound.rs` | One source's sound on an audio device: resampled to the device's rate by the pushing thread into a lock-free ring that the audio callback only reads. |
| session | `src/session.rs` | What is kept between launches, in `session.json` through `airsplice_file::store::Store` (version 1): written to a temporary file, synced and renamed into place. A file that cannot be read, or names a newer version, is set aside as `session.rejected.json` and the window says so above the status bar. |
| show | `src/show.rs` | The `display` section of `.airsplice` show files, and finding a show's monitors among those connected. |
| engine | `src/engine.rs` | The show's state and the work behind it, as a GPUI model with no view code: the catalog and feeds, the routes, the sound and its device, the session and the show file. |
| ui | `src/ui/` | The controls window and the output windows, drawing the engine. |

`source`, `sound`, `session`, `show` and `engine` never depend on `ui`.

## Threads

| Thread | Does |
|---|---|
| UI (main) | Every view and the engine. Each output window takes its source's newest picture at its display's refresh (a pointer swap, no pixels touched). The controls' ticker every 16 ms ticks the engine, which every 750 ms lists the sources again (a read of what discovery found) and opens and closes feeds; the view then opens and closes output windows and takes the controls' previews (at most ten a second). Syphon's announcements arrive here too, on the main run loop. |
| feed-close | One short-lived thread per feed closed: stops the receiver, which joins its threads (one can be inside a 2 s connect), so the UI thread never waits. |
| session-write | Writes `session.json` when a route, the sound or the switch changes; only the newest of changes made meanwhile is written. Started once the session has been read, at launch, on GPUI's background threads with the show it names. |
| omt-discovery | Browses DNS-SD for OMT senders. |
| omt-video, omt-audio | One pair per OMT feed: each connection reads frames; video is decoded from VMX there: on Linux to planes, halved vertically in chroma when opaque and converted to BGRA when it has a key; elsewhere to BGRA. Each reconnects once a second when it drops. |
| syphon-client | One per Syphon feed: its message port; each new frame is copied from the server's surface. |
| spout-receive | One per Spout feed: polls the sender's frame counter and copies new frames out. |
| GPUI background | Reads the session and its show at launch, reads and writes show files, and lists the audio devices at launch and when the device menu opens. |
| sound-device | Opens the audio device and keeps its stream (a cpal stream stays on the thread that made it) until another device is chosen or the sound is set to none, then closes it. The UI thread only starts it and looks at how it went at its next tick. |
| audio callback | cpal: reads the sound ring (no lock, no conversion), skips the oldest sound past 250 ms, plays silence when short. |

## How a picture reaches a monitor

A feed's receiver hands each decoded picture to the feed's shared slot,
numbered. The receiving thread makes it into what GPUI draws before it is
stored, so the UI thread never touches pixels. On Linux the OMT receiver
hands over the planes VMX was decoded to (4:2:2, BT.709 at limited range,
`Receiver::connect_planes`). An opaque picture, one with no alpha plane or
with every alpha value 255, keeps its luma plane as it is and has its
chroma rows averaged in pairs to make 4:2:0 (`gpui::YuvImage`, see
`src/source/yuv.rs`): the patched GPUI uploads it at 1.5 bytes a pixel into
textures it keeps and reuses while the pictures keep their size, and
converts it to RGB on the GPU. A picture with a key is converted to BGRA
by `airsplice_omt::vmx::bgra_from_planes`. That picture, and every picture
on macOS and Windows (where the receivers give BGRA), moves its buffer into
a GPUI image (`RenderImage`, which owns the BGRA bytes): nothing is copied,
but each image is a new texture. Each output window asks GPUI
for its display's next refresh (`Window::on_next_frame`), looks at its
source's newest image then, and redraws only if it is not the one it shows;
a 16 ms timer inside the window does the looking if no refresh has come for
50 ms (a hidden window, or a platform that stops asking). A window frees the
image it drew from its own texture atlas when a new one replaces it; GPUI
frees the textures of planes no longer drawn by itself. The
controls' previews take a picture at most every 100 ms and free theirs the
same way, including those of sources no longer in use.

A monitor's adjustment (`src/adjust.rs`) changes only where the picture is
drawn, never the picture: nothing is resampled or copied for it. It comes
to four points, where the picture's corners land on the monitor, and from
those a projective map from a point of the window back to a point of the
picture (`Adjust::warp`). `src/ui/picture.rs` hands that map to the patched
GPUI (`Window::paint_image_warped`, `paint_yuv_warped`), whose shaders find
the picture's point for each pixel on the GPU. A picture placed as it
comes takes the path it always did. The card's preview draws through the
same code in a box of the monitor's shape, so it shows what the monitor
shows.

## The engine and the UI

`Engine` (`src/engine.rs`) is a GPUI model (`Entity<Engine>`) that holds
the show's state and does its work: the catalog and its listings, the
feeds, the routes (display id to source id), the sound source, device and
the thread opening it, the session and its writer, and the show file with
its saves. It has no view code and knows nothing of windows: the view
tells it which displays are connected (`set_connected`), and its `tick`
does what the window's ticker asks of it. Its tests
(`src/engine/tests.rs`) drive it on GPUI's test platform with no window.

`Station` (`src/ui/station.rs`) is the controls window's view. It observes
the engine and draws it, turns input into calls on it, and keeps what only
windows have: the output windows, the controls' previews and the open
dropdown. Output windows (`src/ui/output.rs`) observe the station, which
passes on the engine's changes, and read the engine for their display's
picture.

Rendering is in `src/ui/view/`: the title and status bars in `mod.rs`
(with the dropdown used throughout), the sources list in `sources.rs`, and
the display cards in `displays.rs`.

The theme, icons and widgets are `airsplice-ui`'s, in the airsplice-common
repository, and every Airsplice app uses them: change them there. So is
the covering of a whole screen by an output window on macOS.

## Module map

| Path | Contents |
|---|---|
| `src/main.rs` | the app: menus, the controls window, quitting |
| `src/source/mod.rs` | source ids, the catalog, feeds |
| `src/source/omt.rs`, `syphon.rs`, `spout.rs` | a feed for each kind, on the shared crates |
| `src/sound.rs` | sound out |
| `src/session.rs` | the saved session |
| `src/engine.rs` | the show's state and work, without a window |
| `src/engine/tests.rs` | the engine's tests |
| `src/ui/station.rs` | the controls' view over the engine; output windows and previews |
| `src/ui/picture.rs` | drawing a picture, image or planes, and freeing it |
| `src/adjust.rs` | how a monitor's picture is placed on it, and the four corners that comes to |
| `src/ui/output.rs` | output windows |
| `src/ui/view/` | rendering |
| `src/ui/tests.rs` | the window's tests |
