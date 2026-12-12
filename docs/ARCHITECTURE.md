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

## Parts today (v0.1)

```mermaid
flowchart LR
    user["You: pick a drive<br/>and a mode"]:::input --> ui["React UI<br/>src/App.tsx"]:::ours
    cli["CLI<br/>tornamesa --drives"]:::input --> rs
    ui -- "invoke('drives')" --> rs["Tauri backend<br/>src-tauri/src/main.rs"]:::ours
    rs -- "sysinfo disk list" --> os["Operating system"]:::external
    rs --> pure["drives.rs<br/>file system → player support"]:::gate
    pure --> list["Drive list<br/>readable by which players"]:::output
    classDef ours fill:#dbeafe,stroke:#2563eb,color:#1e3a8a
    classDef input fill:#ede9fe,stroke:#7c3aed,color:#3b0764
    classDef gate fill:#fef9c3,stroke:#ca8a04,color:#713f12
    classDef output fill:#dcfce7,stroke:#16a34a,color:#14532d
    classDef external fill:#f3f4f6,stroke:#6b7280,color:#374151
```

- `drives.rs` decides which players can read a file system: FAT32 every player, exFAT newer players
  only (CDJ-3000 and later, XDJ-XZ), HFS+ most players, NTFS none.
- `src/drives.ts` holds the matching UI text, the three preparation modes and the drive order.

## Where it is going

```mermaid
flowchart LR
    music["Music files on the drive<br/>read only"]:::input
    serato["Serato crates + tags"]:::input
    rb["rekordbox library on this PC<br/>read only"]:::input
    mode{"Mode<br/>Mixed · From Serato · Automatic"}:::gate
    scan["Track scan<br/>(phase 2)"]:::ours
    ana["Own analysis<br/>Beat This!, key, waveforms<br/>(phase 5)"]:::ours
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
