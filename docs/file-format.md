# File format

Shows are saved in `.airsplice` files: the versioned YAML documents
Airsplice tools share, described in airsplice-common's
`crates/file/README.md`. The monitors are the `display` section. One file
can hold the whole show: airsplice-player's playlist (`player`),
airsplice-graphics' project (`graphics`) and airsplice-lighting's show
(`lighting`) too. Each tool opens its own section and keeps the others,
and any key it does not know, when it writes the file back.

```yaml
version: 1
display:
  version: 1
  outputs_on: true
  sound: omt:STAGE-MAC (Airsplice Player)
  monitors:
  - display: Main display
    id: 1E2A3B4C-0000-1111-2222-333344445555
    source: omt:STAGE-MAC (Airsplice Player)
  - display: Display 2
    id: 37D8832A-2D66-02CA-B9F7-8F30A301B230
    source: syphon:Airsplice Graphics
    adjust:
      fit: fill
      rotate: 90
      mirror: true
      zoom: 0.95
      x: 0.01
      corners: [[0, 0], [-0.02, 0.01], [0, 0], [0, 0]]
```

| Key | Meaning |
|---|---|
| `version` | the section's version, 1 |
| `outputs_on` | whether the outputs are on; on when left out |
| `sound` | the source whose sound plays; none when left out |
| `monitors` | each monitor showing a source |

A monitor:

| Key | Meaning |
|---|---|
| `display` | how it is listed: `Main display`, `Display 2`, ... |
| `id` | its id on the computer that saved the show |
| `source` | what it shows |
| `adjust` | how the picture is placed on it; as it comes when left out |

An adjustment, every key optional. Sizes and distances are fractions of the
monitor, so they mean the same on a monitor of any size:

| Key | Meaning |
|---|---|
| `fit` | `fit` (all of the picture, black beside it), `fill` (the monitor covered, the picture's edges cut off) or `stretch`; `fit` when left out |
| `rotate` | turned clockwise, in degrees: 0, 90, 180 or 270 |
| `mirror` | `true` for left and right swapped |
| `flip` | `true` for top and bottom swapped |
| `zoom` | size, both ways: 1 is as fitted, 0.1 to 4 |
| `width`, `height` | width and height on top of the zoom, 0.1 to 4 each |
| `x`, `y` | moved right and down: 0.5 is half the monitor's width or height, -1 to 1 |
| `corners` | each corner as seen on the monitor (top left, top right, bottom right, bottom left) pulled right and down, -0.5 to 0.5 each way |

A source is its kind and name: `omt:` with the sender as listed
(`HOSTNAME (Name)`), `syphon:` with the server as listed, or `spout:` with
the sender's name.

Opened, each monitor is found by its `id`, else by `display`. One not
connected is kept as it is when the show is saved again.

The section's `version` changes only when one of its keys changes meaning
or shape; adding an optional key does not change it. A show from a newer
version is refused before anything else in it is read.
