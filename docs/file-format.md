# File format

Shows are saved in `.airsplice` files: the versioned YAML documents
Airsplice tools share, described in airsplice-player's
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

A source is its kind and name: `omt:` with the sender as listed
(`HOSTNAME (Name)`), `syphon:` with the server as listed, or `spout:` with
the sender's name.

Opened, each monitor is found by its `id`, else by `display`. One not
connected is kept as it is when the show is saved again.

The section's `version` changes only when one of its keys changes meaning
or shape; adding an optional key does not change it. A show from a newer
version is refused before anything else in it is read.
