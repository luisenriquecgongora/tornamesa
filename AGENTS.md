# Engineering Standards

Tornamesa is a source-available (PolyForm Shield 1.0.0) desktop app and CLI that gets a music drive ready for
Pioneer DJ players with no laptop: it writes the files a rekordbox USB export would (PIONEER/rekordbox/export.pdb,
exportExt.pdb and the USBANLZ analysis files). It also plays: the Play screen is a two-deck DJ program
with stems and console control. Same conventions as the other Oracliom repos.

### 1. Working style
- **Act, don't ask** for routine technical choices (naming, libraries, structure): pick the
  simplest standard idiom and record assumptions in the commit message.
- **Inspect before asking:** answer questions from the code, tests and config first.
- **Ask first only** for destructive or irreversible actions (deleting files, dropping data,
  force-pushing, rewriting history) or truly contradictory requirements.
- **Change manifest:** before a change touching more than one file, show a table of
  target file, nature of change, and breaking impact; then go ahead.

### 2. Product invariants (never break these)
- **Music files are read-only, except for macros.** Tornamesa never converts, re-tags or copies a music file.
  Only a macro (`macros.rs`) may move or rename one, and only on the same drive, after a preview and an explicit
  yes, with a journal written first and an undo. It never replaces or deletes a file.
- **Write only Tornamesa's own folders.** (Macros also update Serato's database and crates, after a backup, so
  moved songs are not lost.) Output goes to `PIONEER/` and Tornamesa's cache folder
  (`.tornamesa/`) on the chosen drive. Anything else on the drive (backups, documents) is never touched.
- **Never auto-delete.** Replacing an existing `PIONEER` export needs a preview and an explicit yes.
- **No telemetry.** Track lists and analysis stay on the machine; nothing is uploaded. The AI helper is off by
  default, only talks to SyntheticBrain on this computer, and never runs while a deck plays.
- **Licences:** no GPL/AGPL code (rbox, Essentia, libKeyFinder) and no non-commercial models (madmom).
  Permissive (MIT, BSD, Apache, MPL-2.0) only; record each dependency's licence in `docs/RESEARCH.md`.
- **OneLibrary (`exportLibrary.db`) stays experimental** and off by default until the legal check and a
  test on a real newest player are done (Jefecito JEF-AD80A8DF).

### 3. Conventional commits
`<type>(<scope>): <imperative subject under 50 chars>`
- Types: `feat`, `fix`, `refactor`, `perf`, `chore`, `test`, `docs`, `build`, `ci`.
- Scopes: `ui`, `scan`, `export`, `analysis`, `tauri`, `docs`, `ci`, `deps`, `config`, `live`.
- Never mention AI, LLMs or prompt tools in commit messages; no AI co-author trailers.

### 4. Commit granularity
- Atomic commits: refactor, then feat/fix, then test. At most 5 staged files per commit
  (lockfiles and docs excluded). Every commit compiles and passes tests.

### 5. Definition of done
- `python scripts/verify.py` passes (frontend build, typecheck and tests; `cargo test`;
  secret scan when gitleaks is installed). Narrow with `--only frontend|rust|secrets`.
- Behaviour changes come with a test. Pure logic lives in plain modules
  (`src/drives.ts`, `src/scan.ts`, `src-tauri/src/tracks.rs`) so it can be tested.

### 6. Repository map
| Path | What lives there |
| :--- | :--- |
| `src/` | React + Vite + TypeScript UI (drive picker, preparation modes). |
| `src/drives.ts` | Pure UI logic: player support labels, modes, drive order. |
| `src/scan.ts` | Scan report types and display helpers. |
| `src/prepare.ts` | What step 4 says before, during and after preparing a drive. |
| `src-tauri/src/drives.rs` | Which file systems Pioneer players read; drive descriptions. |
| `src-tauri/src/audio.rs` | Which files a player can play, from their headers. |
| `src-tauri/src/serato.rs` | Serato library, crates and file-tag cues/grids (read-only). |
| `src-tauri/src/rekordbox_xml.rs` | rekordbox XML export: grids, cues, playlists. |
| `src-tauri/src/anlz.rs` | Writes ANLZ analysis files; grid and cue conversion. |
| `src-tauri/src/waveform.rs` | Decodes audio and computes the players' waveforms. |
| `src-tauri/src/beats.rs` | Finds beat grids from the sound (Beat This! model in `src-tauri/models/`). |
| `src-tauri/src/key.rs` | Finds the musical key from the sound. |
| `src-tauri/src/pdb.rs` | Writes export.pdb / exportExt.pdb (defaults in `pdb_defaults.rs`, generated). |
| `src-tauri/src/export.rs` | "Prepare": writes the drive's `PIONEER` folder; preview by default. |
| `src-tauri/src/prepared.rs` | What was written per track, so the next Prepare skips unchanged ones. |
| `src-tauri/src/tracks.rs` | The read-only scan: sources per mode, playlists, report. |
| `src-tauri/src/live.rs` | DJ screen commands; the session that remembers where every control stands. |
| `src-tauri/src/console.rs` | DJ consoles over MIDI: learned controls, actions, lights. |
| `src-tauri/src/automix.rs`, `src-tauri/live/src/mix.rs` | Automix: carries out, and plans, the change from song to song. |
| `src-tauri/src/macros.rs` | Rearranges and renames music with preview, journal and undo; duplicates. |
| `src-tauri/src/analyze.rs` | Finds beat and key for a whole folder while no deck plays. |
| `src-tauri/src/brain.rs`, `src/brain.ts` | The optional AI helper through SyntheticBrain, like Yapper; checks every answer. |
| `src/crates.ts` | Smart and fixed crates made in Tornamesa. |
| `src/tree.ts`, `src/Explorer.tsx` | Crates and folders as a tree beside the song list. |
| `src-tauri/src/library.rs` | Song list, crates and folders for the DJ screen. |
| `src-tauri/live/` | The DJ engine crate: decks, sync, mixer, sampler, stems, sound cards, ASIO. |
| `src/LiveView.tsx`, `src/live.ts` | The DJ screen and its pure logic. |
| `scripts/fetch_models.py` | Fetches the stem models (not in git). `scripts/draw_logo.py` draws the logo. |
| `src-tauri/src/main.rs` | Tauri commands and the CLI (`--drives`, `--scan`, `--prepare`, `--version`). |
| `tools/xdj-probe/` | Standalone console test for Tornamesa Live; not part of the app build. |
| `tests/` | Node test runner specs for the UI logic. |
| `docs/ARCHITECTURE.md` | Colored diagrams of parts and data flow. |
| `docs/RESEARCH.md` | Pioneer USB formats, players, libraries, licences and the phased plan. |

### 7. Commands
- Install: `npm install`, then `python scripts/fetch_models.py` for stems
- Dev desktop: `npm run tauri dev`
- UI tests: `npm test`
- Build the app: `npm run build:app`
- Verify everything: `python scripts/verify.py`

### 8. Gotchas
- Windows file names are case-insensitive: never give a component and a module names that
  differ only by case (`Drives.tsx` vs `drives.ts`).
- Tauri command arguments are camelCase in the UI and snake_case in Rust.
- `tauri::generate_context!` needs `dist/` to exist: run `npm run build` once before `cargo test`.
- `Engine::process` runs on the sound thread: never allocate, lock or read files there.
- Test sound on a virtual cable or with `Session::silent()`, never through somebody's speakers.
- `src/live.ts` and `console.rs` list the same console functions; a test compares them.
- ANLZ layout changes must keep the byte-for-byte oracle passing:
  `TORNAMESA_ANLZ_ORACLE=<folder of rekordbox ANLZ files> cargo test rebuilt_sections -- --nocapture`.
- Changes to `anlz.rs` or `waveform.rs` that alter the written files must raise `VERSION` in `prepared.rs`, or
  unchanged tracks keep their old files.
- Changes to `beats.rs` that alter grids must raise its `VERSION`, or saved results stay in use. Check them
  against real music with `TORNAMESA_BEATS_CHECK=<folder> cargo test --release real_music -- --nocapture`.
- Tests that write must use a throwaway folder containing `_Serato_`, so it is taken as the drive root;
  otherwise the root is the volume (`C:\`). `export::prepare` refuses the system drive, so they call `prepare_unguarded`.
- The Play screen must fit in 980x640 with no page scroll: only the crates and the song list scroll. A 1080-line
  screen at 150% leaves about 670 pixels, so check `live.css` changes at that height.
- Node's type stripping keeps `import { type X }` as a runtime import: use `import type { X }` in
  modules the tests load.

### 9. Never
- Never read, print or commit `.env` files, keys or tokens.
- Never force-push or rewrite published history.
- Never commit build output, `node_modules/` or `src-tauri/target/`.
- Never delete user files without an explicit, per-item confirmation from the user.
- Never write anywhere on a music drive except `PIONEER/` and Tornamesa's cache folder. Macros are the one
  exception (section 2). Never try them on a real drive in tests: use a throwaway folder.

### 10. Documentation
- Explain structure and flows with text plus a colored Mermaid diagram (palette in
  `docs/ARCHITECTURE.md`); write for an engineer new to the repo.
- Every pull request says what changed and why, how it was verified, and includes a colored
  Mermaid diagram of the changed flow. Changes that add or rewire a part update
  `docs/ARCHITECTURE.md` in the same pull request.
