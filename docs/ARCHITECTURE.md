# Architecture

Tornamesa reads a music drive and the DJ software data that already describes it, and writes the
files a Pioneer player needs to play that drive with no laptop. Music files are only ever read.

## Colour palette

| Colour | Meaning | Mermaid |
| :--- | :--- | :--- |
| Blue | Our code: UI and backend | `classDef ours fill:#dbeafe,stroke:#2563eb,color:#1e3a8a` |
| Purple | Inputs: user actions, the drive, other DJ software | `classDef input fill:#ede9fe,stroke:#7c3aed,color:#3b0764` |
| Yellow | Checks and decisions | `classDef gate fill:#fef9c3,stroke:#ca8a04,color:#713f12` |
| Green | Outputs and stored results | `classDef output fill:#dcfce7,stroke:#16a34a,color:#14532d` |
| Grey | External systems we do not own | `classDef external fill:#f3f4f6,stroke:#6b7280,color:#374151` |
| Dashed | Planned, not built yet | `stroke-dasharray: 5 5` |

## Parts today

```mermaid
flowchart LR
    user["You: drive, mode,<br/>music folder"]:::input --> ui["React UI<br/>App.tsx · ScanResults.tsx<br/>PreparePanel.tsx"]:::ours
    cli["CLI<br/>--drives · --scan · --prepare"]:::input --> main
    ui -- "scan · check · prepare · stop<br/>progress events" --> main["Tauri backend<br/>main.rs"]:::ours
    main --> scan["tracks.rs<br/>walk folder, choose sources by mode"]:::ours
    music["Music files<br/>read only"]:::input --> audio["audio.rs<br/>can the XDJ-XZ play it?"]:::gate
    music --> tags["serato.rs<br/>Markers2 · BeatGrid · Autotags"]:::ours
    sdb["_Serato_<br/>database V2 · crates"]:::input --> tags
    rbx["rekordbox XML export<br/>(optional)"]:::input --> rb["rekordbox_xml.rs<br/>grid · cues · playlists"]:::ours
    audio & tags & rb --> scan
    scan --> report["Scan report<br/>ready / needs analysis /<br/>won't play · playlists"]:::output
    main --> prep["export.rs<br/>Prepare: per track, in parallel"]:::ours
    music --> wave["waveform.rs<br/>decode · measure"]:::ours
    wave -- "sound, with --beats" --> beats["beats.rs<br/>tempo and beat positions<br/>(Beat This! model)"]:::ours
    beats <--> saved["Drive: .tornamesa/<br/>beats already found"]:::output
    wave -- "sound, when no key is tagged" --> key["key.rs<br/>musical key"]:::ours
    audio & tags & rb & wave & beats & key --> prep
    prep --> anlzw["anlz.rs<br/>ANLZ0000.DAT / .EXT"]:::ours
    prep --> pdbw["pdb.rs<br/>export.pdb · exportExt.pdb"]:::ours
    anlzw & pdbw --> drive["Drive: PIONEER/ only"]:::output
    classDef ours fill:#dbeafe,stroke:#2563eb,color:#1e3a8a
    classDef input fill:#ede9fe,stroke:#7c3aed,color:#3b0764
    classDef gate fill:#fef9c3,stroke:#ca8a04,color:#713f12
    classDef output fill:#dcfce7,stroke:#16a34a,color:#14532d
```

- `drives.rs` decides which players can read a file system: FAT32 every player, exFAT newer players
  only (CDJ-3000 and later, XDJ-XZ), HFS+ most players, NTFS none.
- `audio.rs` reads only file headers: WAV `fmt `, AIFF `COMM`, FLAC STREAMINFO and the MP4 sample
  description. The XDJ-XZ plays MP3, AAC, and WAV/AIFF/FLAC at 16 or 24 bit and 44.1 or 48 kHz; it
  does not play ALAC or 32-bit float WAV.
- `serato.rs` reads the drive's `_Serato_/database V2` (BPM, key), its crates, and the GEOB frames
  Serato writes into each file's ID3 tag (MP3, and the `id3 ` chunk of WAV/AIFF). M4A and FLAC tags
  are not read yet, so their Serato cues are not carried over.
- `rekordbox_xml.rs` reads rekordbox's XML export. Moved files are matched by file name and size.
  A damaged, cut-off or unrelated file is refused, so half a library never passes for a whole one.
  The encrypted `master.db` is never opened.
- `tracks.rs` combines them per mode, in parallel, and builds the report. Nothing is written.
  Automatic mode ignores Serato and rekordbox but keeps the BPM and key in ordinary ID3 tags.
- `anlz.rs` builds the player's analysis files (`ANLZ0000.DAT` / `.EXT`): path, beat grid (from Serato
  grid markers or rekordbox tempos), hot cues and memory cues/loops with colours, and the waveform
  sections. `waveform.rs` computes those: it decodes a track (symphonia), measures it 150 times a second
  and encodes the values with a scaling fitted to rekordbox's own waveforms.
- `pdb.rs` writes the track database: 4096-byte DeviceSQL pages with tracks, artists, albums, genres,
  keys, playlists and their entries (an album is its name plus its album artist), plus the default rows every rekordbox export has (colours, browse
  menu, My Tag categories, in `pdb_defaults.rs`).
- `export.rs` is "Prepare": for every playable track it decodes the audio, takes the grid and cues from
  the mode's source, writes the track's analysis folder, then writes the database with one playlist
  folder per source (Serato crates, rekordbox, Folders). Without `--write` it is a preview that writes
  nothing. It writes only under `PIONEER/` (and `.tornamesa/`, below), through temporary names, never deletes, refuses the
  computer's own drive (it checks the real disk, even when the folder has Serato data), and needs
  `--replace` to replace an existing export, never together with `--limit`. In the
  app, `PreparePanel.tsx` does the same after a scan: `check` says whether an export is already there or the
  drive is refused, the user says yes, `prepare` writes and sends progress events, and `stop` ends the run.
  The track database is written last, so a stopped run leaves the old one in place.
- `prepared.rs` remembers what was written per track in `.tornamesa/prepared.jsonl`. The next run leaves a track
  alone when its music file, grid, cues and both analysis files are the same as then, which skips the decoding.
  The track database is always written whole, from the same data a full run would have.

```mermaid
flowchart LR
    song["Playable track"]:::input --> known{"Same file, grid, cues<br/>and analysis files?"}:::gate
    memory[".tornamesa/<br/>prepared.jsonl"]:::output --> known
    known -- yes --> row["Row for the track list"]:::ours
    known -- no --> decode["Decode, waveforms,<br/>key and beats"]:::ours --> files["Analysis files"]:::output
    files --> memory
    decode --> row --> db["export.pdb<br/>written last"]:::output
    classDef ours fill:#dbeafe,stroke:#2563eb,color:#1e3a8a
    classDef input fill:#ede9fe,stroke:#7c3aed,color:#3b0764
    classDef gate fill:#fef9c3,stroke:#ca8a04,color:#713f12
    classDef output fill:#dcfce7,stroke:#16a34a,color:#14532d
```

- `beats.rs` finds the grid of a track that no DJ program has one for, when `--beats` is given. The
  Beat This! model scores 50 frames a second; `fit` looks for the one steady tempo behind the beats and
  refuses the track when under half of them agree; `attack_shift` then moves the grid onto the start of
  the sound, because the model is 3 to 15 ms late. It listens to three 30-second parts first, and to the
  rest only when those do not clearly agree. A tag at half or double the tempo decides between the two.
  Results are appended to `.tornamesa/beats.jsonl` one by one, so a stopped run continues. The model runs
  one part at a time, on every core, to keep memory low. A preview only uses results already saved.
  Not covered yet: tracks whose beat jumps at an edit.
- `key.rs` finds the key of a track that has none in its tags. It adds up how strongly each of the 12
  notes sounds and picks the major or minor key that fits best, or none when the fit is weak. It is
  quick, so it always runs, in previews too. Against 187 tracks with Serato keys, 4 in 5 get a key: about
  two thirds of those are the same as Serato's, and 94% mix well with it.

## Playing live

The Play screen is a DJ program: two decks, a mixer, stems and a console. The engine is its own crate,
`src-tauri/live`, so it can be tested without a window or a sound card.

```mermaid
flowchart LR
    screen["Play screen<br/>src/LiveView.tsx"]:::ours
    midi["DJ console<br/>controls and lights"]:::input
    con["src-tauri/src/console.rs<br/>learned controls"]:::ours
    ses["Session in live.rs<br/>where every control stands"]:::gate
    song["Music file<br/>read only"]:::input
    load["load.rs<br/>decode"]:::ours
    stems["stems.rs<br/>4 parts, in the background"]:::ours
    eng["engine.rs<br/>decks, sync, mixer"]:::ours
    out["output.rs / asio.rs<br/>sound card or console"]:::output
    screen -- actions --> ses
    midi --> con -- the same actions --> ses
    ses -- 30 times a second --> screen
    ses -- lights --> con --> midi
    ses -- queue --> eng --> out
    song --> load --> eng
    load --> stems --> eng
    classDef ours fill:#dbeafe,stroke:#2563eb,color:#1e3a8a
    classDef input fill:#ede9fe,stroke:#7c3aed,color:#3b0764
    classDef gate fill:#fef9c3,stroke:#ca8a04,color:#713f12
    classDef output fill:#dcfce7,stroke:#16a34a,color:#14532d
```

- **One truth for controls.** The screen and the console send the same actions to the `Session`, which
  remembers where each knob and switch stands. The screen draws what the session says, so a fader moved on
  the console moves on the screen too.
- **The sound thread never waits.** `Engine::process` does not allocate, lock or read files. Commands
  arrive through a queue and its state leaves through atomics. A test counts allocations.
- **Stems** are split in blocks of about 10 seconds, the one nearest the playhead first. "Melody" is the
  song minus the other three parts, so all four together are the original song.
- **Consoles are taught, not guessed.** `live/src/console.rs` learns a control from what the console sends
  when somebody uses it. The result is saved per console in the app's settings folder.
- **Mix on console** sends each deck to its own output pair and hides the mixer on screen.
- **Nothing is written to the music drive.** Grids found while playing are kept in the app's data folder.

### Crates and folders

```mermaid
flowchart LR
    lib["library.rs<br/>songs and Serato crates"]:::input
    own["crates.ts<br/>your crates, kept on this computer"]:::ours
    tree["tree.ts<br/>nests names, counts songs"]:::ours
    exp["Explorer.tsx<br/>open, find, drop"]:::ours
    list["Songs.tsx<br/>song list"]:::output
    lib --> tree
    own --> tree --> exp -- chosen crate or folder --> list
    list -- drag songs --> exp -- add, rename, remove --> own
    classDef ours fill:#dbeafe,stroke:#2563eb,color:#1e3a8a
    classDef input fill:#ede9fe,stroke:#7c3aed,color:#3b0764
    classDef output fill:#dcfce7,stroke:#16a34a,color:#14532d
```

A crate or folder shows the songs of everything inside it, each once. Dragging copies a song's path into a crate made
in Tornamesa. No file moves, and Serato's crates and smart crates take no drops. The window setting `dragDropEnabled`
is off because on Windows it would stop dragging inside the page.

### Automix

`mix.rs` plans a change from the two songs' grids and where their music starts and ends: a beat-matched blend of
up to 64 beats on a phrase, a filtered cut when the tempos are over 8% apart, or a fade when no beat is known.
`automix.rs` looks at the decks 100 times a second and moves the normal controls, so the screen shows it and
anybody can take over. Its tests run a real engine without a sound card.

## Macros

```mermaid
flowchart LR
    songs["Song list and tags"]:::input --> plan["macros.rs: plan<br/>changes nothing"]:::ours
    plan --> yes{"Preview<br/>and a yes"}:::gate
    yes --> journal["Journal + Serato backup<br/>.tornamesa/moves"]:::output
    journal --> move["Rename files<br/>never replace one"]:::ours
    move --> serato["Point Serato at them<br/>database V2, crates"]:::output
    serato -- cannot be updated --> back["Files go back"]:::ours
    journal -- Undo --> move
    classDef ours fill:#dbeafe,stroke:#2563eb,color:#1e3a8a
    classDef input fill:#ede9fe,stroke:#7c3aed,color:#3b0764
    classDef gate fill:#fef9c3,stroke:#ca8a04,color:#713f12
    classDef output fill:#dcfce7,stroke:#16a34a,color:#14532d
```

The journal is written before the first file moves, so even a run cut off by a power loss can be undone. A
Serato file that is not built the way we know stops the whole run.

The AI helper (`brain.rs`) uses SyntheticBrain, the model manager shared with Yapper and the PlaatoOS Companion: it
asks for the active model, uses the same context size so no second copy is loaded, skips models with a
non-commercial licence, and reads the access key from the file SyntheticBrain writes, sending it only to
127.0.0.1. It refuses to start while a deck plays and hangs up when one starts. Afterwards it frees the model if
Tornamesa loaded it and no other app used it in the last 10 minutes. `brain.ts` turns answers into rules
over the real song list, so a made-up song or genre cannot get in.

`tools/xdj-probe/` is a separate program, not part of the app: it records what a DJ console sends over
USB and which audio channels it offers, to plan Tornamesa Live. See its `README.md`.

## Where it is going

```mermaid
flowchart LR
    music["Music files on the drive<br/>read only"]:::input
    serato["Serato crates + tags"]:::input
    rb["rekordbox library on this PC<br/>read only"]:::input
    mode{"Mode<br/>Mixed · From Serato · Automatic"}:::gate
    scan["Track scan<br/>(phase 2)"]:::ours
    ana["Own analysis<br/>beats, key, waveforms<br/>(phase 5)"]:::ours
    anlz["PIONEER/USBANLZ<br/>.DAT .EXT .2EX (phase 3)"]:::output
    pdb["PIONEER/rekordbox<br/>export.pdb + exportExt.pdb (phase 4)"]:::output
    one["exportLibrary.db<br/>OneLibrary, experimental (phase 7)"]:::output
    music --> scan
    serato --> mode
    rb --> mode
    mode --> scan --> ana --> anlz & pdb
    scan --> anlz & pdb
    pdb -.-> one
    classDef ours fill:#dbeafe,stroke:#2563eb,color:#1e3a8a,stroke-dasharray: 5 5
    classDef input fill:#ede9fe,stroke:#7c3aed,color:#3b0764
    classDef gate fill:#fef9c3,stroke:#ca8a04,color:#713f12
    classDef output fill:#dcfce7,stroke:#16a34a,color:#14532d,stroke-dasharray: 5 5
```

The three modes:

| Mode | When to use it | Where cues, grids and playlists come from |
| :--- | :--- | :--- |
| Mixed (default) | A drive you have played from Serato and rekordbox | Serato first, then rekordbox, then Tornamesa's own analysis |
| From Serato | Your Serato crates are the source of truth | Serato crates, beat grids and cue points as they are |
| Automatic | Plain downloaded files, no DJ software data | Tornamesa analyses every track; one playlist per folder |
