# Tornamesa

Get a music drive ready for Pioneer DJ players, so you can plug it into a CDJ or XDJ and play with
**no laptop at the booth**. Tornamesa writes the same files a rekordbox USB export does, next to your
music, without moving, copying or changing a single song.

```mermaid
flowchart LR
    drive["Your music drive<br/>MP3 · WAV · AIFF · M4A"]:::input --> t["Tornamesa"]:::ours
    dj["Serato / rekordbox data<br/>(if you have any)"]:::input --> t
    t --> out["PIONEER folder on the same drive"]:::output --> player["XDJ-XZ · CDJ-3000"]:::external
    classDef ours fill:#dbeafe,stroke:#2563eb,color:#1e3a8a
    classDef input fill:#ede9fe,stroke:#7c3aed,color:#3b0764
    classDef output fill:#dcfce7,stroke:#16a34a,color:#14532d
    classDef external fill:#f3f4f6,stroke:#6b7280,color:#374151
```

## Status

Early. Tornamesa lists your drives, and scans a music folder (read-only) to show:
- which tracks already have a beat grid and cue points from Serato or rekordbox, and which need analysis;
- which files the XDJ-XZ cannot play (for example 32-bit float WAV);
- the playlists that will be on the drive (Serato crates, rekordbox playlists, folders).

It can also **prepare** the drive, in the app (step 4) or from the command line: it writes the `PIONEER` folder players read
(track database, playlists, beat grids, cues and waveforms). Tracks with no Serato or rekordbox grid
play without one, unless you tick "Find the beats" (`--beats` on the command line): Tornamesa then listens to them and finds the beats itself.
What comes next: [the plan](docs/RESEARCH.md#phased-plan).

## Play live

The **Play** screen is a DJ program with two decks. Open your music folder, double-click a song and play.
- Stacked waveforms, beat sync, key lock, hot cues from Serato or rekordbox, loops and scratching.
- **Stems**: turn the vocals, drums, bass or melody of a song on and off while it plays.
- A mixer on screen, or "Mix on console" to send each deck to its own channel of a console.
- **DJ consoles** over MIDI: pick yours, press "Set up" and Tornamesa asks for one control at a time.
  Whatever you move on the console also moves on the screen.

- **Automix** plays the open crate by itself: it picks songs with a close tempo and a key that mixes, matches the
  beat, changes on a phrase, swaps the bass and never lets two voices sing at once.
- **Crates and folders** open like in a file explorer. Drag songs or whole folders into your own crates; Serato's
  crates are only read.
- **Sampler**: four banks of eight pads for short sounds from your crates.

It has not been tried on a real console yet. Setting new cues and recording are not there yet.

## Macros

Big jobs on the whole collection. Each shows what it would do first, asks, and can be undone.
- **Reorganize** songs into folders by genre, BPM and key, artist, year or month added. Serato's library and crates
  are updated, with a backup.
- **Clean up names**, **find duplicates** (put aside, never deleted), **smart crates** and **analyze everything**.
- **AI helper**, off by default: makes crates from a description and suggests genres with the model active in
  SyntheticBrain, on your own computer. It never runs while music plays.

## Three ways to prepare a drive

- **Mixed** (default): uses your Serato cues and crates, then your rekordbox analysis, and analyses
  whatever neither has.
- **From Serato:** turns your Serato crates, beat grids and cue points into Pioneer files as they are.
- **Automatic:** for plain downloaded files with no DJ software data. Makes one playlist per
  folder and uses the BPM and key already in the files' ordinary tags. Add `--beats` for beat grids.

In every mode, a track with no key in its tags gets one from its sound when the key is clear.

## Which players

| Drive format | Players that read it |
| :--- | :--- |
| FAT32 | Every Pioneer player (files up to 4 GB) |
| exFAT | CDJ-3000, CDJ-3000X, XDJ-XZ, XDJ-RX3, XDJ-AZ, OPUS-QUAD, OMNIS-DUO |
| HFS+ | Most players |
| NTFS | None |

The newest players (CDJ-3000X, OPUS-QUAD, OMNIS-DUO, XDJ-AZ) also need an encrypted "OneLibrary"
database. Tornamesa will add it later as an experimental option; until then, use rekordbox once for
those players. Why: [docs/RESEARCH.md](docs/RESEARCH.md#why-onelibrary-waits).

## Command line

```
tornamesa --drives                          list drives and which players can read them
tornamesa --scan F:\Music                    read-only scan, Mixed mode
tornamesa --scan F:\Music --mode serato      only Serato data (or --mode auto: none)
tornamesa --scan F:\Music --rekordbox-xml rekordbox.xml --json
tornamesa --prepare F:\Music                 preview: what would be written (writes nothing)
tornamesa --prepare F:\Music --limit 50      preview the first 50 tracks only
tornamesa --prepare F:\Music --write         write F:\PIONEER (never touches music files)
tornamesa --prepare F:\Music --write --replace   replace an existing export
tornamesa --prepare F:\Music --write --beats     also find the beats of tracks with no grid (slow)
tornamesa --version
```

`--write` needs a USB stick or external drive: players cannot read the computer's own drive, so
Tornamesa refuses to write there. `--limit` cannot replace an existing export, because the drive would
keep only those few tracks.

Run it again after adding music or changing cues: tracks that did not change are kept as they are, so only new and
changed ones take time.

`--beats` takes from ten seconds to over a minute per track, so a big library takes many hours. You can stop it
at any time: finished tracks are remembered in `.tornamesa/` on the drive. A track without one steady
beat (live drums, or an edit where the beat jumps) gets no grid, because a wrong one is worse than none.

## Develop

```
npm install
python scripts/fetch_models.py   # the stem models, 80 MB
npm run tauri dev
python scripts/verify.py
```

## Licence

[PolyForm Shield 1.0.0](LICENSE). Not affiliated with Pioneer DJ, AlphaTheta or Serato;
rekordbox, CDJ and XDJ are their trademarks.
