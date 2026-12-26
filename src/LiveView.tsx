import { useCallback, useEffect, useMemo, useRef, useState, type MutableRefObject } from "react";
import { automix, automixNow, closeCard, consoleOpen, consolePorts, listCards, onConsoleBrowse, onConsoleLoad, loadSong, onGrid, onLibraryProgress, onLoaded, openCard, readLibrary, readNow, tellDeck, tellMixer } from "./liveApi";
import { clock, DESK_START, mixOrder, moved } from "./live";
import type { Card, DeckAction, DeckNow, Library, Loaded, Mark, MixerAction, Now, Song } from "./live";
import { kept, lists, type OwnCrate } from "./crates";
import { ConsoleSetup } from "./ConsoleSetup";
import { Deck } from "./Deck";
import { Knob } from "./Knob";
import { Meter, Mixer } from "./Mixer";
import { Sampler, type SamplerHandle } from "./Sampler";
import { Songs, type Remote } from "./Songs";
import { CloseUp, waveBytes, type Live } from "./Wave";
import "./live.css";

const IDLE: DeckNow = { seconds: 0, tempo: 1, cue: 0, looping: null, level: 0, playing: false, synced: false, stems: 0, stemsHere: false };
/** `marks` is null while the beat is still being looked for. */
interface Slot { song: Song | null; loaded: Loaded | null; bytes: Uint8Array | null; marks: Mark[] | null; loading: boolean; error: string }
const EMPTY: Slot = { song: null, loaded: null, bytes: null, marks: null, loading: false, error: "" };

/** Keys: left deck A S D and 1-4, right deck L K J and 7-0. */
const KEYS: Record<string, [number, "play" | "cue" | "sync" | number]> = {
  a: [0, "play"], s: [0, "cue"], d: [0, "sync"], "1": [0, 0], "2": [0, 1], "3": [0, 2], "4": [0, 3],
  l: [1, "play"], k: [1, "cue"], j: [1, "sync"], "7": [1, 0], "8": [1, 1], "9": [1, 2], "0": [1, 3],
};

/** The bottom row of keys plays the sampler. */
const PAD_KEYS = ["z", "x", "c", "v", "b", "n", "m", ","];

/** Choices kept for next time, on this computer only. */
const recall = (id: string) => localStorage.getItem(`tornamesa.${id}`) ?? "";
const keep = (id: string, v: string) => localStorage.setItem(`tornamesa.${id}`, v);

export function LiveView({ startFolder, playing, hidden, own, refresh, onLibrary }: { startFolder: string; hidden: boolean; own: OwnCrate[]; refresh: number; onLibrary: (l: Library, folder: string) => void; playing: MutableRefObject<boolean> }) {
  // The list takes a second to arrive; the default card can be used at once.
  const [cards, setCards] = useState<Card[]>([{ id: "", name: "System default" }]);
  const [card, setCard] = useState(recall("card"));
  const [ownMixer, setOwnMixer] = useState(recall("mixer") === "console");
  const [desk, setDesk] = useState(DESK_START);
  /** When a control was last moved on screen: until the engine has heard, its answer is old. */
  const touched = useRef(0);
  const [consoles, setConsoles] = useState<string[]>([]);
  const [wanted, setWanted] = useState(recall("console"));
  const [connected, setConnected] = useState("");
  const [setup, setSetup] = useState(false);
  const remote = useRef<Remote | null>(null);
  const sampler = useRef<SamplerHandle | null>(null);
  const [sound, setSound] = useState<{ rate: number; channels: number } | null>(null);
  const [folder, setFolder] = useState(recall("folder") || startFolder);
  const [library, setLibrary] = useState<Library | null>(null);
  const [reading, setReading] = useState<[number, number] | null>(null);
  const [slots, setSlots] = useState<[Slot, Slot]>([EMPTY, EMPTY]);
  const [now, setNow] = useState<Now | null>(null);
  const [error, setError] = useState("");
  const live = [useRef<Live | null>(null), useRef<Live | null>(null)];
  const latest = useRef({ slots, now, sound, library });
  latest.current = { slots, now, sound, library };

  // Consoles may be plugged in, or pulled out and put back, at any time.
  useEffect(() => {
    let stop = false;
    let open = "";
    let refused = false;
    const look = async () => {
      const found = await consolePorts().catch(() => [] as string[]);
      if (stop) return;
      setConsoles((old) => (old.join() === found.join() ? old : found));
      const want = found.includes(wanted) ? wanted : "";
      if (want === open) return;
      try {
        await consoleOpen(want);
        refused = false;
        open = want;
        if (!stop) setConnected(want);
      } catch (e) {
        // Keep trying, but say it once.
        if (!refused && !stop) setError(String(e));
        refused = true;
      }
    };
    look();
    const again = setInterval(look, 3000);
    return () => { stop = true; clearInterval(again); };
  }, [wanted]);

  useEffect(() => {
    listCards()
      .then((c) => { setCards(c); setCard((now) => (c.some((x) => x.id === now) ? now : "")); })
      .catch((e) => setError(String(e)));
    if (recall("folder")) read(recall("folder"));
    const off = [
      onLoaded((deck, l) => {
        const name = l.path.split(/[\\/]/).pop() ?? "";
        const song = latest.current.library?.songs.find((x) => x.path === l.path) ?? { path: l.path, title: name, artist: "", bpm: null, key: null, length: l.seconds };
        setSlots((s) => s.map((x, i) => (i === deck ? { ...EMPTY, song, loaded: l, bytes: waveBytes(l.wave), marks: l.marks.length ? l.marks : null } : x)) as [Slot, Slot]);
      }),
      onConsoleBrowse((by) => remote.current?.go(by)),
      onConsoleLoad((deck) => remote.current?.load(deck)),
      onLibraryProgress((done, total) => setReading([done, total])),
      onGrid((deck, path, marks) => setSlots((s) => s.map((x, i) => (i === deck && x.loaded?.path === path ? { ...x, marks } : x)) as [Slot, Slot])),
    ];
    return () => { off.forEach((o) => o.then((f) => f())); closeCard().catch(() => {}); };
  }, []);

  // Ask the engine 30 times a second; the numbers on screen change 10 times a second.
  useEffect(() => {
    if (!sound) return;
    let stop = false;
    let shown = 0;
    let peaks = [0, 0, 0];
    const ask = async () => {
      while (!stop) {
        const n = await readNow().catch(() => null);
        const t = performance.now();
        if (n && !stop) {
          live.forEach((l, i) => { l.current = { now: n.decks[i], at: t }; });
          peaks = [n.decks[0].level, n.decks[1].level, n.master].map((v, i) => Math.max(v, peaks[i]));
          if (t - shown > 100) {
            shown = t;
            if (t - touched.current > 300) setDesk(n.desk);
            setNow({ ...n, master: peaks[2], decks: n.decks.map((d, i) => ({ ...d, level: peaks[i] ?? d.level })) });
            peaks = [0, 0, 0];
          }
        }
        await new Promise((r) => setTimeout(r, 33));
      }
    };
    ask();
    return () => { stop = true; };
  }, [sound]);

  const tell = useCallback((deck: number, a: DeckAction) => { touched.current = performance.now(); setDesk((d) => moved(d, a, deck)); tellDeck(deck, a).catch((e) => setError(String(e))); }, []);
  const mixer = useCallback((a: MixerAction) => { touched.current = performance.now(); setDesk((d) => moved(d, a)); tellMixer(a).catch((e) => setError(String(e))); }, []);

  // Drives are found a moment after the window opens.
  useEffect(() => { setFolder((f) => f || startFolder); }, [startFolder]);

  const soundOn = async (): Promise<boolean> => {
    setError("");
    try {
      const s = await openCard(card, ownMixer);
      setSlots([EMPTY, EMPTY]);
      setNow(null);
      setDesk(DESK_START);
      keep("card", card);
      keep("mixer", ownMixer ? "console" : "app");
      setSound(s);
      latest.current.sound = s;
      return true;
    } catch (e) { setError(String(e)); return false; }
  };
  const turnOn = useRef(soundOn);
  turnOn.current = soundOn;
  const soundOff = () => { closeCard().catch(() => {}); setSound(null); setNow(null); setDesk(DESK_START); setSlots([EMPTY, EMPTY]); };

  const read = (from: string) => {
    setError("");
    setReading([0, 0]);
    readLibrary(from).then((l) => { l.songs.forEach((s) => { s.genre ||= kept<Record<string, string>>("genres", {})[s.path] ?? ""; }); setLibrary(l); onLibrary(l, from); keep("folder", from); }).catch((e) => setError(String(e))).finally(() => setReading(null));
  };

  // Songs moved or were analysed: read them again.
  useEffect(() => { if (refresh && recall("folder")) read(recall("folder")); }, [refresh]);
  const all = useMemo(() => library && { ...library, lists: [...lists(own, library.songs, Date.now() / 1000), ...library.lists] }, [library, own]);

  const load = useCallback(async (song: Song, wanted?: number) => {
    if (!latest.current.sound && !(await turnOn.current())) return;
    const { slots, now } = latest.current;
    const free = [0, 1].filter((i) => !now?.decks[i].playing && !slots[i].loading);
    const deck = wanted ?? free.find((i) => !slots[i].loaded) ?? free[0];
    if (deck === undefined) return setError("Both decks are playing. Stop one before loading another song.");
    const set = (next: Partial<Slot>) => setSlots((s) => s.map((x, i) => (i === deck ? { ...x, ...next } : x)) as [Slot, Slot]);
    setError("");
    set({ loading: true, error: "" });
    loadSong(deck, song.path)
      .then((l) => set({ song, loaded: l, bytes: waveBytes(l.wave), marks: l.marks.length ? l.marks : null, loading: false }))
      .catch((e) => set({ loading: false, error: `${song.title}: ${e}` }));
  }, []);

  useEffect(() => {
    if (hidden) return;
    const act = (e: KeyboardEvent) => {
      const k = KEYS[e.key.toLowerCase()];
      const pad = PAD_KEYS.indexOf(e.key.toLowerCase());
      const typing = e.target instanceof HTMLInputElement && e.target.type !== "range";
      if (typing || e.repeat || e.ctrlKey || e.metaKey || e.altKey) return;
      if (pad >= 0 && e.type === "keydown") return sampler.current?.hit(pad);
      if (!k) return;
      const [deck, what] = k;
      const { slots, now } = latest.current;
      if (!slots[deck].loaded || !now) return;
      if (typeof what === "number") {
        const c = slots[deck].loaded?.cues.find((x) => x.index === what);
        if (c && e.type === "keydown") tell(deck, { do: "hotCue", value: c.seconds });
      } else if (what === "cue") tell(deck, { do: e.type === "keydown" ? "cueDown" : "cueUp" });
      else if (e.type === "keyup") return;
      else if (what === "play") tell(deck, { do: now.decks[deck].playing ? "pause" : "play" });
      else tell(deck, { do: "sync", value: !now.decks[deck].synced });
    };
    addEventListener("keydown", act);
    addEventListener("keyup", act);
    return () => { removeEventListener("keydown", act); removeEventListener("keyup", act); };
  }, [tell, hidden]);

  const decks = [now?.decks[0] ?? IDLE, now?.decks[1] ?? IDLE];
  playing.current = decks.some((d) => d.playing);
  const lead = decks.findIndex((d) => d.playing);
  const turn = (id: MixerAction["do"], v: number) => { if (sound) mixer({ do: id, value: v }); };
  const auto = now?.automix ?? null;
  const toggleAuto = async () => {
    if (auto) return automix([]).catch((e) => setError(String(e)));
    const list = remote.current?.songs() ?? [];
    if (!list.length) return setError("Open a folder or crate with songs first: automix plays what is in the list.");
    if (!sound && !(await soundOn())) return;
    const start = lead >= 0 ? slots[lead].song : null;
    automix(mixOrder(list, start).map((s) => s.path)).catch((e) => setError(String(e)));
  };
  const phones = (sound?.channels ?? 0) >= 4 && !ownMixer;

  return (
    <div className="live" hidden={hidden}>
      <div className="top">
        <form onSubmit={(e) => { e.preventDefault(); read(folder); }}>
          <input aria-label="Music folder" placeholder="Music folder, for example F:\Music" value={folder} onChange={(e) => setFolder(e.target.value)} />
          <button disabled={!folder || !!reading}>{library ? "RELOAD" : "OPEN"}</button>
        </form>
        <select aria-label="Sound card" value={card} disabled={!!sound} onChange={(e) => setCard(e.target.value)}>{cards.map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}</select>
        <label title="For a console that mixes by itself, such as the XDJ-XZ: each deck goes to its own channel"><input type="checkbox" checked={ownMixer} disabled={!!sound} onChange={(e) => setOwnMixer(e.target.checked)} />Mix on console</label>
        <button className={sound ? "on" : ""} aria-pressed={!!sound} title={sound ? `${sound.rate / 1000} kHz, ${sound.channels} outputs` : "Turns on by itself when you load a song"} onClick={() => (sound ? soundOff() : soundOn())}>SOUND {sound ? "ON" : "OFF"}</button>
        <select aria-label="DJ console" value={wanted} title="The console that controls Tornamesa" onChange={(e) => { setWanted(e.target.value); keep("console", e.target.value); }}>
          <option value="">No console</option>
          {[...new Set([...consoles, ...(wanted ? [wanted] : [])])].map((c) => <option key={c} value={c}>{c}{consoles.includes(c) ? "" : " (unplugged)"}</option>)}
        </select>
        {connected && <button className={setup ? "on" : ""} onClick={() => setSetup(!setup)}>SET UP</button>}
        {!!now?.late && <span className="warn" title="The computer was too busy to make sound in time">{now.late} dropouts</span>}
        <button className={auto ? "on" : ""} aria-pressed={!!auto} title="Plays and mixes the songs in the list by itself, best matches first" onClick={toggleAuto}>AUTOMIX</button>
        {auto && <span className="auto" title={auto.skipped.length ? `Could not open: ${auto.skipped.join(", ")}` : undefined}>{auto.mixing ? "mixing…" : auto.wait !== null ? `next mix in ${clock(auto.wait)}` : "getting ready…"} · {auto.left} to come</span>}
        {auto?.wait != null && <button onClick={() => automixNow().catch((e) => setError(String(e)))}>MIX NOW</button>}
        <span className="grow" />
        {phones && <Knob label="PHONES" min={0} home={0.8} value={desk.phonesVolume} onChange={(v) => turn("phonesVolume", v)} />}
        {phones && <Knob label="CUE/MST" min={0} value={desk.phonesMix} onChange={(v) => turn("phonesMix", v)} />}
        {!ownMixer && <Knob label="MASTER" min={0} home={0.8} value={desk.master} onChange={(v) => turn("master", v)} />}
        {!ownMixer && <Meter level={now?.master ?? 0} />}
      </div>
      {now?.lost && <p className="bad" role="alert">The sound card was disconnected. Turn the sound off and on again.</p>}
      {error && <p className="bad" role="alert">{error}</p>}

      {setup && connected && <ConsoleSetup key={connected} name={connected} ownMixer={ownMixer} close={() => setSetup(false)} />}
      <div className="closeups">
        {slots.map((s, i) => <CloseUp key={i} song={s.loaded} bytes={s.bytes} marks={s.marks ?? []} live={live[i]} tell={(a) => tell(i, a)} />)}
      </div>
      <div className={`desk ${ownMixer ? "no-mixer" : ""}`}>
        {slots.map((s, i) => (
          <Deck key={`${i}${!!sound}`} n={i + 1} {...s} now={decks[i]} desk={desk.decks[i]} live={live[i]} stemError={now?.stemError ?? null} tell={(a) => tell(i, a)} />
        ))}
        {!ownMixer && <Mixer desk={desk} levels={decks.map((d) => d.level)} phones={phones} tellDeck={sound ? tell : () => {}} tell={sound ? mixer : () => {}} />}
      </div>
      <Sampler key={refresh} handle={sampler} sound={!!sound} on={now?.pads ?? []} volume={desk.sampler} chosen={() => remote.current?.chosen()} turnOn={() => turnOn.current()} setVolume={(v) => turn("sampler", v)} onError={setError} />
      <Songs remote={remote} library={all} reading={reading ? `Reading your songs… ${reading[1] ? `${reading[0]} of ${reading[1]}` : ""}` : ""} load={load} loaded={slots.map((s) => s.loaded?.path ?? null)} playingKey={lead >= 0 ? slots[lead].song?.key ?? null : null} />
      <p className="keys">Keys &nbsp; Deck 1: <b>A</b> play <b>S</b> cue <b>D</b> sync <b>1–4</b> hot cues &nbsp;·&nbsp; Deck 2: <b>L</b> play <b>K</b> cue <b>J</b> sync <b>7–0</b> hot cues &nbsp;·&nbsp; Pads: <b>Z</b> to <b>,</b> &nbsp;·&nbsp; List: <b>↑↓</b> choose <b>Enter</b> load <b>Shift ←→</b> load on that deck</p>
    </div>
  );
}
