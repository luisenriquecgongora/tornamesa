# Research: what a Pioneer player reads, and how we build it

Researched December 2026. Pioneer publishes no specification of these files; everything below comes
from community reverse-engineering, Pioneer/AlphaTheta notices and product pages. Sources at the end.

## What rekordbox writes to a USB drive

```mermaid
flowchart TD
    music["Music files<br/>stay where they are"]:::input
    subgraph USB["The drive"]
      pdb["PIONEER/rekordbox/export.pdb<br/>Device Library: tracks, paths, playlists"]:::output
      ext["PIONEER/rekordbox/exportExt.pdb<br/>extra tags"]:::output
      anlz["PIONEER/USBANLZ/…/ANLZ0000.DAT .EXT .2EX<br/>beat grid, waveforms, cues, phrases"]:::output
      one["PIONEER/rekordbox/exportLibrary.db<br/>OneLibrary, SQLCipher-encrypted"]:::gate
    end
    music --> pdb & anlz
    pdb --> older["CDJ-3000, XDJ-XZ, XDJ-RX3,<br/>CDJ-2000NXS2 and older"]:::external
    one --> newest["CDJ-3000X, OPUS-QUAD,<br/>OMNIS-DUO, XDJ-AZ"]:::external
    anlz --> older & newest
    classDef input fill:#ede9fe,stroke:#7c3aed,color:#3b0764
    classDef gate fill:#fef9c3,stroke:#ca8a04,color:#713f12
    classDef output fill:#dcfce7,stroke:#16a34a,color:#14532d
    classDef external fill:#f3f4f6,stroke:#6b7280,color:#374151
```

- **export.pdb** ("Device Library"): a custom binary database (DeviceSQL pages) of tracks, artists,
  albums, keys, colours, file paths and playlists. Read by every Pioneer player except the newest ones.
- **exportExt.pdb**: extra tag and track information alongside export.pdb.
- **ANLZ files** (per track, `.DAT`, `.EXT`, `.2EX`): tagged sections with the beat grid, preview and
  detail waveforms (monochrome, colour, 3-band), hot cues, memory cues, loops and song structure.
- **exportLibrary.db** ("OneLibrary", formerly Device Library Plus): an SQLite database encrypted with
  SQLCipher 4 using one key shared by every rekordbox install. rekordbox 7.2.11+ writes both libraries;
  7.3.0 (December 2026) keeps them in sync automatically.
- File systems: FAT32 (all players), exFAT (CDJ-3000, CDJ-3000X, XDJ-XZ, XDJ-RX3, XDJ-AZ, OPUS-QUAD,
  OMNIS-DUO), HFS+ (most). NTFS is not read.

## What the XDJ-XZ plays

MP3, AAC, WAV, AIFF and FLAC (FLAC from firmware 1.10); WAV, AIFF and FLAC at 16 or 24 bit and 44.1 or
48 kHz. ALAC is not supported. Some players reject WAV files with a WAVE_FORMAT_EXTENSIBLE header.
On the author's drive (December 2026) the scan found 1,023 of 9,634 files the XDJ-XZ cannot play,
972 of them 32-bit float WAVs, mostly production samples.

## Reading what Serato and rekordbox already know

- **Serato** keeps BPM and key in `_Serato_/database V2` on each drive, crates in
  `_Serato_/Subcrates/*.crate`, and cue points, loops and the beat grid in each file's tags
  ("Serato Markers2" is base64 inside a GEOB frame; "Serato BeatGrid" is binary). Layout from
  Holzhaus/serato-tags (MIT).
- **rekordbox** is read from its XML export (File > Export Collection in xml format), its documented
  interchange format, rather than the encrypted `master.db`: no extracted key is needed.

## Writing ANLZ files (phase 3)

Tornamesa writes the analysis files itself (`src-tauri/src/anlz.rs`). rekordcrate can parse and
serialise them, but its section types have private fields, so other code cannot build new ones;
it is used only in tests.

How the writer is checked:
- **Byte-for-byte against rekordbox.** An opt-in test (`TORNAMESA_ANLZ_ORACLE=<folder>`) rebuilds every
  section of real rekordbox files from their own data and requires identical bytes. On the author's
  rekordbox library (December 2026): **15,868 files, 111,012 sections, no differences** (path, beat
  grid, the five waveform sections, empty cue lists, file header). rekordcrate's demo export also matches.
- **Cue entries** (`PCPT`, `PCP2`) could not be compared that way: rekordbox 6 keeps cues in its
  database and only writes them into ANLZ files on a USB export. Their layout follows Deep Symmetry's
  notes; rekordcrate must parse our loops and grids. Sources disagree on one value: a single cue
  point's type byte is 1 in Deep Symmetry, pyrekordbox and Mixxx, and 0 in rekordcrate. Tornamesa
  writes 1. The first XDJ-XZ test (phase 4) settles it.
- Real files differ from the notes in places, and the real files win: the waveform header constant is
  `00010000` (notes: `00100000`) and the beat grid's second header value is `00080000`.
- Serato hot cue colours are mapped to the nearest of rekordbox's 62 hot cue palette colours.
- Not written yet: the VBR seek index (`PVBR`), the extended beat grid (`PQT2`), song structure (`PSSI`)
  and the `.2EX` 3-band waveforms.

## Computing waveforms

Players need waveforms Tornamesa has to compute itself (`src-tauri/src/waveform.rs`):
1. **Decode** the track with symphonia (MPL-2.0; MP3, AAC/M4A, WAV, AIFF, FLAC) and mix to mono.
2. **Measure** 150 slices a second: peak level, and the energy in three bands (below 200 Hz, 200 Hz to
   2.5 kHz, above 2.5 kHz) from simple filters.
3. **Encode** for each section: blue waveforms (height + whiteness), colour detail (height + red/green/blue)
   and the 400-, 100- and 1200-column previews.

No public source says how rekordbox scales these numbers, so the scaling is **fitted to rekordbox**: an
opt-in test (`TORNAMESA_WAVE_ORACLE` = rekordbox's analysis folder, `TORNAMESA_WAVE_MUSIC` = the music)
decodes tracks rekordbox already analysed and fits each value. On 20 tracks (December 2026), mean error
against rekordbox, with "always guess rekordbox's average" in brackets:

| Value | Range | Error | Constant guess |
| :--- | :--- | :--- | :--- |
| Height (peak²) | 0–31 | 1.2 | 7.3 |
| Whiteness (share of highs) | 0–7 | 1.2 | 1.8 |
| Red (lows vs the strongest band) | 0–7 | 0.8 | 2.6 |
| Green (mids vs the strongest band) | 0–7 | 0.6 | 1.4 |
| Blue (highs vs the strongest band) | 0–7 | 0.7 | 1.9 |

So the shape is very close and the colours are close, not identical. The 1200-column colour preview
(`PWV4`) reuses these values; its first two bytes are not understood publicly and are an estimate.
Waveforms only affect what the screen shows, never playback, cues or sync.

## Writing export.pdb (phase 4)

`src-tauri/src/pdb.rs` writes the track database from Deep Symmetry's notes and rekordbox's own files:
- **Pages:** 4096 bytes. Each table starts with an index page (flags `0x64`), then data pages (flags
  `0x24`) holding rows from the front and a row index from the back, in groups of 16 offsets plus a
  presence mask. Rows are 4-byte aligned; rekordbox leaves 52 spare bytes after every track row.
- **Row counts** at page offset `0x18` are one 24-bit value: offsets used (low 13 bits) and rows present
  (high 11 bits). `index_shift` in track, artist and album rows is the row's position on its page × 0x20.
- **Defaults:** colour labels, browse-menu columns, menu tables 17–19 and the My Tag categories of
  `exportExt.pdb` are copied byte for byte from an empty rekordbox 6 export (rekordcrate's MPL-2.0 test
  data) into `pdb_defaults.rs`.
- **Checks:** with no music, the files equal rekordbox's empty export page for page, apart from fields
  that only record rekordbox's own editing history (sequence numbers, spare-page pointers).
  rekordcrate reads back tracks spread over several pages, artists with accents, albums, keys,
  playlists and entries.
- **Unknowns written as rekordbox does:** the track row's bitmask `0x000c0700`, the constant at
  `0x18`, the strings "3" and "ON" (hot cue autoload). The value at `0x14` looks like a hash in rekordbox
  files; Tornamesa writes a hash of the path. Artwork is not written yet.
- **Speed:** preparing takes about 0.13 s per track on an 8-core laptop (decoding for waveforms
  dominates), so about 20 minutes for 9,600 tracks.

## Existing open-source work and licences

| Project | What it does | Licence | Use in Tornamesa |
| :--- | :--- | :--- | :--- |
| crate-digger (Java) | Kaitai specs for PDB and ANLZ | EPL-2.0 / MPL-2.0 / LGPL-3.0 | Format reference |
| rekordcrate (Rust) | Parses PDB and ANLZ | MPL-2.0 | Test-only dependency: must read what we write |
| symphonia 0.5 (Rust) | Pure-Rust audio decoding | MPL-2.0 | Dependency: decodes tracks for waveforms |
| pyrekordbox (Python) | Reads PDB, ANLZ, rekordbox master.db; PDB writing proposed (PR #231) | MIT | Test oracle; reading the rekordbox library |
| rekordbox-pdb / -rs | Read and write export.pdb | Not stated; check before use | Reference only until licensed |
| openboxxx, rekordcraft, cdj-media | Young export.pdb + ANLZ writers | Check | Reference |
| rbox | Reads and writes OneLibrary | GPL-3.0 | **Not usable** (copyleft) |
| serato-tags (Holzhaus) | Serato tag layouts (Markers2, BeatGrid, Autotags) | MIT | Format reference |
| id3, walkdir, quick-xml, base64, rayon (Rust crates) | ID3 tags, folder walk, XML, base64, parallel scan | MIT / MIT-Apache / Unlicense-MIT | Used in phase 2 |
| Beat This! (CPJKU, 2024) | State-of-the-art beat and downbeat tracking; ONNX/C++ ports | MIT (code and weights) | Ships in the app: `small0` weights exported to ONNX (opset 17, input 1x1500x128), in `src-tauri/models/beat-this` with its licence |
| rten, rten-tensor (Rust) | Runs ONNX models on the CPU, no native library | MIT / Apache-2.0 | Runs Beat This! |
| realfft (Rust) | Fast Fourier transform | MIT | Spectrogram for beat analysis |
| cpal 0.18 (Rust) | Sound output on every system | Apache-2.0 | Plays the DJ screen; ASIO is our own code (`live/src/asio.rs`), without Steinberg's SDK |
| audio_thread_priority (Rust) | Puts the sound thread first (through cpal `realtime`) | MPL-2.0 | Stops dropouts on a busy computer |
| rtrb (Rust) | Queue without locks | MIT / Apache-2.0 | Carries commands to the sound thread |
| midir (Rust) | MIDI input and output | MIT | Talks to DJ consoles |
| ureq 3 (Rust) | Small HTTP client, built without TLS | MIT / Apache-2.0 | Asks the optional AI helper on this computer |
| Spleeter 4 stems (Deezer, 2019) | Splits a song into vocals, drums, bass and the rest | MIT for "source code and pre-trained models" in the [paper](https://doi.org/10.21105/joss.02154). The README names only the code, and deezer/spleeter#898 asks about it without an answer | Ships in the app, fetched by `scripts/fetch_models.py` with fixed checksums, never committed. ONNX export by Best-Practice on Hugging Face (Apache-2.0); its weights equal Deezer's bit for bit |
| madmom | Beat tracking (DBN) | Code BSD; models non-commercial; DBN patented | **Not usable** |
| Essentia, libKeyFinder | Key detection | AGPL-3.0 / GPL-3.0 | **Not usable**; `key.rs` is our own simple method instead |

## Why OneLibrary waits

1. It is encrypted; writing it means using the shared key extracted from rekordbox.
2. Using that key is a legal grey area. Interoperability exceptions exist in the EU and US, but this
   needs a legal check before a public release.
3. The format is new and still changing (renamed, dual export from 7.2.11, auto-sync from 7.3.0).
4. The only complete open writer is GPL-3.0, which conflicts with PolyForm Shield.
5. We have no newest player to test on; the XDJ-XZ only proves the Device Library.

Until then the newest players can use one rekordbox export from the prepared drive.
Explainer page: https://claude.ai/artifact/1ZFvFgcNVFQHyPAYEyNV1s

## Phased plan

Tracked in Jefecito under epic JEF-81E68F4C.

| Phase | Ticket | What |
| :--- | :--- | :--- |
| 1 | JEF-44DC2427 | Repo skeleton, standards, CI, release; drive list with player support |
| 2 | JEF-84A4746B | Read-only track scan with Serato and rekordbox data, per mode |
| 3 | JEF-8A144678 | Write ANLZ files, checked against rekordcrate and pyrekordbox |
| 4 | JEF-C734EB89 | Write export.pdb + exportExt.pdb; first test on the XDJ-XZ |
| 5 | JEF-7DBB3882 | Own analysis (Beat This!, key, waveforms) for tracks with no DJ data |
| 6 | JEF-EA535736 | Desktop app: progress, ready list, incremental updates, mode picker |
| 7 | JEF-AD80A8DF | OneLibrary, experimental, after a legal check and hardware test |

## Sources

- crate-digger: https://github.com/Deep-Symmetry/crate-digger
- rekordcrate: https://github.com/Holzhaus/rekordcrate
- pyrekordbox PR #231: https://github.com/dylanljones/pyrekordbox/pull/231
- rekordbox-pdb: https://github.com/fragmede/rekordbox-pdb
- openboxxx: https://github.com/sparkly-quasar/openboxxx
- rekordcraft: https://github.com/dan1luv/rekordcraft
- cdj-media: https://github.com/johlrogge/cdj-media
- rbox: https://github.com/leo-io/rbox
- Beat This!: https://github.com/CPJKU/beat_this
- OneLibrary encryption notes: https://gist.github.com/0xdevalias/b803476793b56f7c45e6361799168eb0
- rekordbox OneLibrary FAQ: https://rekordbox.com/en/support/faq/onelibrary-7
- rekordbox 7.3.0 notice: https://rekordbox.com/en/2026/12/important-notice-rekordbox-ver-7-3-0-automatically-sync-the-libraries-on-your-usb-storage-devices/
- AlphaTheta USB notice: https://alphatheta.com/en/information/important-notice-for-customers-using-usb-devices-with-our-dj-equipment/
- XDJ-XZ specifications: https://www.pioneerdj.com/en/product/all-in-one-system/xdj-xz/black/specifications/
- OneLibrary export guide (file systems): https://cdn.rekordbox.com/files/20260317132052/OneLibrary-Compatible-USB-Device-Export-.pdf
