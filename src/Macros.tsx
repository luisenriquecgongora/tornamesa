import { useEffect, useRef, useState, type ReactNode } from "react";
import { arrangePrompt, arrangeSchema, COMMON, genrePrompt, genreSchema, genresOf, readArrangement, readGenres, readWish, SYSTEM, wishPrompt, wishSchema, type Arrangement } from "./brain";
import { fits, follow, keepAs, kept, say, type OwnCrate, type Rule } from "./crates";
import { formatBytes } from "./format";
import { mixOrder, type Song } from "./live";
import {
  analyzeAll, brainAsk, brainDone, brainOpen, brainState, macroApply, macroCopies, macroLast, macroPlan, macroRemoveEmpty, macroSetAside, macroUndo, onAnalyze,
  type AnalyzeNow, type BrainNow, type Copies, type Done, type MacroKind, type Preview,
} from "./liveApi";

const ARRANGE: [Arrangement, string, string][] = [
  ["genre", "Genre", "House / Artist / song.mp3"], ["bpm", "BPM and key", "120-124 BPM / 8A / song.mp3"], ["artist", "Artist", "Artist / song.mp3"],
  ["year", "Year", "2024 / song.mp3"], ["added", "Month added", "2024-05 / song.mp3"],
];
const TOOLS = [
  ["reorganize", "Reorganize folders", "Moves your songs into new folders"], ["names", "Clean up names", "Artist - Title, without the leftovers"], ["copies", "Find duplicates", "The same song saved twice"],
  ["crates", "Smart crates", "Crates that fill themselves"], ["analyze", "Analyze everything", "Beat and key for every song"], ["ai", "AI helper", "Optional, on this computer"],
] as const;
type Tool = (typeof TOOLS)[number][0];
const SHOWN = 300;

interface Props { hidden: boolean; library: { songs: Song[]; folder: string } | null; own: OwnCrate[]; setOwn: (o: OwnCrate[]) => void; reload: () => void }

/** Big jobs on the whole collection. Everything that touches files shows first and asks. */
export function Macros({ hidden, library, own, setOwn, reload }: Props) {
  const [tool, setTool] = useState<Tool>("reorganize");
  const [error, setError] = useState("");
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState("");
  const [undoable, setUndoable] = useState<number | null>(null);
  const [empty, setEmpty] = useState<string[]>([]);
  const folder = library?.folder ?? "";
  const songs = library?.songs ?? [];

  const look = () => { if (folder) macroLast(folder).then(setUndoable).catch(() => {}); };
  useEffect(look, [folder, hidden]);
  // What was said about one folder must not stand above another.
  useEffect(() => { setEmpty([]); setNote(""); setError(""); }, [folder]);
  const run = async <T,>(what: string, f: () => Promise<T>): Promise<T | null> => {
    setError(""); setNote(""); setBusy(what);
    try { return await f(); } catch (e) { setError(String(e instanceof Error ? e.message : e)); return null; } finally { setBusy(""); }
  };
  const here = useRef(folder);
  here.current = folder;
  const finished = (d: Done | null, words: string) => {
    if (d) {
      // Crates, pads and accepted genres keep pointing at the songs.
      for (const id of ["crates", "pads", "genres"]) { const v = kept<unknown>(id, null); if (v) keepAs(id, follow(v, d.paths)); }
      // Another folder may have been opened while the songs moved.
      const same = here.current === folder;
      if (same) setEmpty(d.empty);
      setNote(`${words} ${d.moved} songs${same ? "" : ` in ${folder}`}.${d.failed.length ? ` ${d.failed.length} stayed where they were: ${d.failed.slice(0, 3).join("; ")}` : ""}`);
      reload();
    }
    look();
  };
  const shared = { folder, songs, busy: !!busy, run, finished };

  return (
    <div className="macros" hidden={hidden}>
      <nav aria-label="Macros">
        {TOOLS.map(([id, name, what]) => <button key={id} className={tool === id ? "on" : ""} aria-current={tool === id} onClick={() => { setTool(id); setError(""); setNote(""); }}><b>{name}</b><span>{what}</span></button>)}
      </nav>
      <section>
        {!library ? <p className="muted">Open your music folder on the Play screen first.</p> : (
          <>
            <p className="muted">{songs.length} songs in {folder}</p>
            {!!undoable && <p className="notice"><span>The last change moved {undoable} songs.</span><button disabled={!!busy} onClick={() => run("Putting everything back…", () => macroUndo(folder)).then((d) => finished(d, "Put back"))}>Undo it</button></p>}
            {!!empty.length && <p className="notice"><span>{empty.length === 1 ? "1 folder is" : `${empty.length} folders are`} empty now.</span><button onClick={() => run("", () => macroRemoveEmpty(folder, empty)).then((n) => { if (n !== null) { setEmpty([]); setNote(`Removed ${n} empty folders.`); } })}>Remove the empty folders</button></p>}
            {busy && <p role="status">{busy}</p>}
            {note && <p className="good" role="status">{note}</p>}
            {error && <p className="bad" role="alert">{error}</p>}
            {tool === "reorganize" && <Moves key={`r ${folder}`} {...shared} />}
            {tool === "names" && <Moves key={`n ${folder}`} {...shared} names />}
            {tool === "copies" && <Duplicates key={folder} {...shared} />}
            {tool === "crates" && <SmartCrates songs={songs} own={own} setOwn={setOwn} />}
            {tool === "analyze" && <AnalyzeTool folder={folder} songs={songs} reload={reload} onError={setError} />}
            {tool === "ai" && <Helper key={folder} {...shared} own={own} setOwn={setOwn} reload={reload} setNote={setNote} />}
          </>
        )}
      </section>
    </div>
  );
}

interface Shared { folder: string; songs: Song[]; busy: boolean; run: <T>(what: string, f: () => Promise<T>) => Promise<T | null>; finished: (d: Done | null, words: string) => void }

function Moves({ folder, busy, run, finished, names }: Shared & { names?: boolean }) {
  const [kind, setKind] = useState<MacroKind>(names ? "names" : "genre");
  const [plan, setPlan] = useState<Preview | null>(null);
  const [without, setWithout] = useState<Set<string>>(new Set());
  const [sure, setSure] = useState(false);
  useEffect(() => { setPlan(null); setSure(false); }, [folder, kind]);
  const show = () => run("Reading the songs…", () => macroPlan(folder, kind, kept("genres", {}))).then((p) => { setPlan(p); setWithout(new Set()); setSure(false); });
  const n = (plan?.moves.length ?? 0) - without.size;
  return (
    <>
      <h2>{names ? "Clean up file names" : "Reorganize folders"}</h2>
      <p className="muted">{names ? "Removes things like (Official Video) and [HD] and keeps (Remix) and (Extended Mix). Only the file name changes: nothing inside the song." : "Songs move into new folders inside the same music folder. Nothing is copied or deleted."}</p>
      {!names && <div className="choices" role="radiogroup" aria-label="Arrange by">{ARRANGE.map(([id, name, example]) => <button key={id} role="radio" aria-checked={kind === id} className={kind === id ? "on" : ""} onClick={() => setKind(id)}><b>{name}</b><span>{example}</span></button>)}</div>}
      <button className="primary" disabled={busy} onClick={show}>Show what would change</button>
      {plan && (
        <>
          <p><b>{plan.moves.length}</b> songs would {names ? "get a new name" : "move"}, {plan.stay} stay as they are.{plan.unknown ? ` ${plan.unknown} go to "Unknown", because nothing says where they belong.` : ""}</p>
          {!!plan.moves.length && (
            <>
              <div className="moves">{plan.moves.slice(0, SHOWN).map((m) => (
                <label key={m.from}><input type="checkbox" checked={!without.has(m.from)} onChange={() => setWithout((w) => { const x = new Set(w); if (!x.delete(m.from)) x.add(m.from); return x; })} /><span>{m.from}</span><span>→ {m.to}</span></label>
              ))}{plan.moves.length > SHOWN && <p className="muted">and {plan.moves.length - SHOWN} more</p>}</div>
              <p className="muted">{plan.serato ? "Your Serato library and crates are updated too, with a copy kept. Close Serato first. " : ""}rekordbox will have to find these songs again.{plan.pioneer ? " This drive has a Pioneer export: prepare the drive again afterwards, or players will not find the songs." : ""} You can undo this.</p>
              {!sure ? <button className="primary" disabled={busy || !n} onClick={() => setSure(true)}>{names ? "Rename" : "Move"} {n} songs…</button> : (
                <p className="notice"><span>{names ? "Rename" : "Move"} {n} files in {folder} now?</span><button className="primary" disabled={busy} onClick={() => { setSure(false); setPlan(null); run(names ? "Renaming…" : "Moving…", () => macroApply([...without])).then((d) => finished(d, names ? "Renamed" : "Moved")); }}>Yes, do it</button><button onClick={() => setSure(false)}>No</button></p>
              )}
            </>
          )}
        </>
      )}
    </>
  );
}

function Duplicates({ folder, busy, run, finished }: Shared) {
  const [found, setFound] = useState<Copies[] | null>(null);
  const [out, setOut] = useState<Set<string>>(new Set());
  const [sure, setSure] = useState(false);
  useEffect(() => setFound(null), [folder]);
  // At least one of each group always stays.
  const whole = found?.some((c) => c.files.every((f) => out.has(f.path)));
  return (
    <>
      <h2>Find duplicates</h2>
      <p className="muted">Tick the copies you do not want. They are put aside in the folder .tornamesa on the same drive, not deleted, and you can undo it.</p>
      <button className="primary" disabled={busy} onClick={() => run("Comparing songs…", () => macroCopies(folder)).then((f) => { setFound(f); setOut(new Set()); setSure(false); })}>Look for duplicates</button>
      {found && !found.length && <p>No duplicates.</p>}
      {!!found?.length && (
        <>
          <div className="moves">{found.map((c, i) => (
            <fieldset key={i}><legend>{c.exact ? "Exactly the same file" : "Same name and length: listen before you choose"}</legend>
              {c.files.map((f) => <label key={f.path}><input type="checkbox" checked={out.has(f.path)} onChange={() => { setSure(false); setOut((o) => { const x = new Set(o); if (!x.delete(f.path)) x.add(f.path); return x; }); }} /><span>{f.path}</span><span>{formatBytes(f.size)}</span></label>)}
            </fieldset>
          ))}</div>
          {whole && <p className="bad">Leave at least one of each group.</p>}
          {!sure ? <button className="primary" disabled={busy || !out.size || whole} onClick={() => setSure(true)}>Put {out.size} aside…</button> : (
            <p className="notice"><span>Put these {out.size} files aside now?</span><button className="primary" onClick={() => { setSure(false); setFound(null); run("Moving…", () => macroSetAside(folder, [...out])).then((d) => finished(d, "Put aside")); }}>Yes, do it</button><button onClick={() => setSure(false)}>No</button></p>
          )}
        </>
      )}
    </>
  );
}

const split = (t: string) => t.split(",").map((x) => x.trim()).filter(Boolean);
function SmartCrates({ songs, own, setOwn }: { songs: Song[]; own: OwnCrate[]; setOwn: (o: OwnCrate[]) => void }) {
  const [f, setF] = useState({ name: "", bpmMin: "", bpmMax: "", genres: "", words: "", key: "", addedDays: "" });
  const rule: Rule = { bpmMin: Number(f.bpmMin) || undefined, bpmMax: Number(f.bpmMax) || undefined, genres: split(f.genres), words: split(f.words), key: f.key.trim() || undefined, addedDays: Number(f.addedDays) || undefined };
  const now = Date.now() / 1000;
  const field = (id: keyof typeof f, label: string, hint: string): ReactNode => <label>{label}<input value={f[id]} placeholder={hint} list={id === "genres" ? "genres" : undefined} onChange={(e) => setF({ ...f, [id]: e.target.value })} /></label>;
  return (
    <>
      <h2>Smart crates</h2>
      <p className="muted">A smart crate always holds the songs that fit its rule. It shows on the Play screen and works with automix. No file moves.</p>
      <form className="rule" onSubmit={(e) => { e.preventDefault(); setOwn([...own, { name: f.name.trim(), rule }]); setF({ ...f, name: "" }); }}>
        {field("name", "Name", "Friday warm-up")}{field("bpmMin", "BPM from", "120")}{field("bpmMax", "BPM to", "126")}{field("genres", "Genre", "House, Techno")}{field("words", "Words in title or artist", "remix")}{field("key", "Mixes with key", "8A")}{field("addedDays", "Added in the last days", "30")}
        <datalist id="genres">{genresOf(songs).map((g) => <option key={g} value={g} />)}</datalist>
        <p>{songs.filter((s) => fits(s, rule, now)).length} songs fit now.</p>
        <button className="primary" disabled={!f.name.trim() || own.some((o) => o.name === f.name.trim())}>Make the crate</button>
      </form>
      {own.map((c) => <p key={c.name} className="notice"><span><b>{c.name}</b> · {c.rule ? say(c.rule) : `${c.paths?.length ?? 0} chosen songs`}</span><button onClick={() => setOwn(own.filter((o) => o !== c))}>Remove crate</button></p>)}
    </>
  );
}

function AnalyzeTool({ folder, songs, reload, onError }: { folder: string; songs: Song[]; reload: () => void; onError: (e: string) => void }) {
  const [now, setNow] = useState<AnalyzeNow | null>(null);
  useEffect(() => {
    const off = onAnalyze((p) => { setNow(p); if (p.finished && p.done) reload(); });
    return () => { off.then((f) => f()); };
  }, []);
  const [bpm, key] = [songs.filter((s) => !s.bpm).length, songs.filter((s) => !s.key).length];
  const going = !!now && !now.finished;
  return (
    <>
      <h2>Analyze everything</h2>
      <p>{bpm} songs have no BPM and {key} have no key.</p>
      <p className="muted">Tornamesa listens to each one. It waits while a deck plays, and you can stop and go on later. The results stay on this computer; the songs do not change.</p>
      {going && <p role="status">{now.waiting ? "Waiting until the music stops. " : ""}{now.done} of {now.total}<progress max={now.total} value={now.done} /></p>}
      {now?.finished && <p className="good" role="status">Finished: {now.done} of {now.total} songs. A few may have no clear beat or key.</p>}
      <button className="primary" disabled={!bpm && !key && !going} onClick={() => { if (!going) setNow({ done: 0, total: 0, waiting: false, finished: false }); analyzeAll(going ? "" : folder).catch((e) => onError(String(e))); }}>{going ? "Stop" : "Start"}</button>
    </>
  );
}

const BATCH = 15;

function Helper({ songs, busy, run, own, setOwn, reload, setNote }: Shared & { own: OwnCrate[]; setOwn: (o: OwnCrate[]) => void; reload: () => void; setNote: (n: string) => void }) {
  const [on, setOn] = useState(kept("ai", false));
  const [brain, setBrain] = useState<BrainNow | null>(null);
  const [wish, setWish] = useState("");
  const [crate, setCrate] = useState<{ name: string; songs: Song[]; rule: Rule } | null>(null);
  const [left, setLeft] = useState<Set<string>>(new Set());
  const [genres, setGenres] = useState<[string, string][] | null>(null);
  const [advice, setAdvice] = useState("");
  /** What waits for a yes before the model is loaded. */
  const [ask, setAsk] = useState<(() => void) | null>(null);
  const stop = useRef(false);
  const look = () => run("", brainState).then(setBrain);
  useEffect(() => { if (on) look(); }, [on]);
  const name = (path: string) => { const s = songs.find((x) => x.path === path); return s ? `${s.artist ? `${s.artist} - ` : ""}${s.title}` : path; };

  if (!on) {
    return (
      <>
        <h2>AI helper</h2>
        <p>Off. It can make crates from a description, suggest missing genres, choose a folder arrangement and guide automix.</p>
        <p className="muted">It uses the model that is active in SyntheticBrain, on this computer, like Yapper does. Your song list is not sent anywhere else. It never runs while music plays, and frees the memory afterwards unless another app needs the model.</p>
        <button className="primary" onClick={() => { setOn(true); keepAs("ai", true); }}>Turn on the AI helper</button>
      </>
    );
  }
  const question = (prompt: string, schema: unknown) => brainAsk(SYSTEM, prompt, schema);
  /** Frees the memory when a job ends, however it ends. */
  const job = async (f: () => Promise<unknown>) => { try { await f(); } finally { await brainDone().catch(() => {}); brainState().then(setBrain).catch(() => {}); } };
  // Reading a model from the drive is most of the wait.
  const thinking = brain?.loaded ? "Thinking…" : "Loading the model and thinking… The first answer can take a minute.";
  const first = (f: () => Promise<unknown>) => setAsk(() => () => { job(f); });
  const makeCrate = () => run(thinking, async () => readWish(await question(wishPrompt(wish, songs), wishSchema(songs)), songs)).then((r) => { if (r) { setLeft(new Set()); setCrate({ name: r.wish.name, songs: r.songs, rule: r.wish }); } });
  const missing = songs.filter((s) => !s.genre?.trim());
  const findGenres = async () => {
    const names = [...new Set([...genresOf(songs), ...COMMON])];
    const got: [string, string][] = [];
    stop.current = false;
    setGenres([]);
    for (let i = 0; i < missing.length && !stop.current; i += BATCH) {
      const part = missing.slice(i, i + BATCH);
      const r = await run(`Thinking… ${i} of ${missing.length} songs`, async () => readGenres(await question(genrePrompt(part), genreSchema(part, names)), part, names));
      if (!r) break;
      got.push(...r);
      setGenres([...got]);
    }
    stop.current = true;
  };
  return (
    <>
      <h2>AI helper</h2>
      <p className="notice"><span>{!brain ? "Looking for SyntheticBrain…" : !brain.installed ? "SyntheticBrain is not installed. PlaatoOS Companion can set it up." : !brain.running ? "SyntheticBrain is not running." : !brain.ready ? `The active model ${brain.model} is not downloaded.` : !brain.allowed ? `The licence of ${brain.model} does not allow commercial use.` : `SyntheticBrain is ready with ${brain.model}${brain.loaded ? ", already in memory" : ""}.`}</span>
        {brain?.installed && !brain.running && <button className="primary" disabled={busy} onClick={() => run("Starting SyntheticBrain…", () => brainOpen(false)).then(look)}>Start it</button>}
        {brain?.running && <button disabled={busy} onClick={() => run("", () => brainOpen(true))}>Choose a model in SyntheticBrain</button>}
        <button disabled={busy} onClick={look}>Check again</button>
        <button onClick={() => { setOn(false); keepAs("ai", false); }}>Turn off</button>
      </p>
      {ask && <p className="notice"><span>Run {brain?.model} in SyntheticBrain now? {brain?.loaded ? "It is already in memory for another app." : `It takes about ${formatBytes(brain?.size ?? 0)} of memory and frees it afterwards.`} If you press Play it stops.</span><button className="primary" onClick={() => { setAsk(null); ask(); }}>Yes, run it</button><button onClick={() => setAsk(null)}>No</button></p>}
      {brain?.running && brain.ready && brain.allowed && (
        <fieldset disabled={busy || !!ask}>
          <h3>Make a crate or a set</h3>
          <textarea rows={2} value={wish} placeholder="A sunset set: start slow, more energy at the end, about 20 songs" onChange={(e) => setWish(e.target.value)} />
          <button className="primary" disabled={!wish.trim()} onClick={() => first(makeCrate)}>Suggest songs</button>
          {crate && (
            <div>
              <p><b>{crate.name}</b> · {crate.songs.length} songs · {say(crate.rule)}</p>
              <div className="moves">{crate.songs.map((s) => <label key={s.path}><input type="checkbox" checked={!left.has(s.path)} onChange={() => setLeft((l) => { const x = new Set(l); if (!x.delete(s.path)) x.add(s.path); return x; })} /><span>{name(s.path)}</span><span>{s.bpm?.toFixed(0) ?? ""}</span></label>)}</div>
              <button className="primary" disabled={!crate.songs.length} onClick={() => {
                const chosen = crate.songs.filter((s) => !left.has(s.path));
                const title = own.some((o) => o.name === crate.name) ? `${crate.name} ${own.length + 1}` : crate.name;
                setOwn([...own, { name: title, paths: (crate.rule as { order?: string }).order === "any" ? mixOrder(chosen, null).map((s) => s.path) : chosen.map((s) => s.path) }]);
                setCrate(null); setNote(`Saved the crate "${title}". Open it on the Play screen; automix can play it.`);
              }}>Save as a crate</button>
            </div>
          )}
          <h3>Missing genres</h3>
          <p className="muted">{missing.length} songs have no genre. The AI guesses from artist and title and is often wrong, so check the list. Accepted genres are kept in Tornamesa; your files do not change.</p>
          <button className="primary" disabled={!missing.length} onClick={() => first(findGenres)}>Suggest genres</button>
          <h3>Folder arrangement</h3>
          <button className="primary" onClick={() => first(() => run(thinking, async () => readArrangement(await question(arrangePrompt(songs), arrangeSchema))).then((r) => r && setAdvice(`${ARRANGE.find((a) => a[0] === r.by)?.[1]}: ${r.why}`)))}>Suggest an arrangement</button>
          {advice && <p>{advice} You can preview it under Reorganize folders.</p>}
        </fieldset>
      )}
      {busy && !stop.current && genres && <button onClick={() => { stop.current = true; }}>Stop after this answer</button>}
      {!!genres?.length && (
        <>
          <div className="moves">{genres.slice(0, SHOWN).map(([p, g]) => <label key={p}><input type="checkbox" checked onChange={() => setGenres(genres.filter((x) => x[0] !== p))} /><span>{name(p)}</span><span>{g}</span></label>)}{genres.length > SHOWN && <p className="muted">and {genres.length - SHOWN} more</p>}</div>
          <button className="primary" disabled={busy} onClick={() => { keepAs("genres", { ...kept<Record<string, string>>("genres", {}), ...Object.fromEntries(genres) }); setNote(`Kept ${genres.length} genres.`); setGenres(null); reload(); }}>Accept these {genres.length} genres</button>
        </>
      )}
    </>
  );
}
