import type { MutableRefObject } from "react";
import { Cover } from "./Cover";
import { bpmAt, clock, keyColour, STEMS, wheel, type DeckAction, type DeckDesk, type DeckNow, type Loaded, type Mark, type Song, type StemName } from "./live";
import { Platter } from "./Platter";
import { Overview, type Live } from "./Wave";

const LOOPS: [number, string][] = [[0.5, "1/2"], [1, "1"], [2, "2"], [4, "4"], [8, "8"], [16, "16"]];
const RANGES = [8, 16, 50];
const STEM_LABEL: Record<StemName, string> = { vocals: "VOCAL", drums: "DRUMS", bass: "BASS", other: "MELODY" };
const ALL: Record<StemName, boolean> = { vocals: true, drums: true, bass: true, other: true };

interface Props {
  n: number; song: Song | null; loaded: Loaded | null; bytes: Uint8Array | null; marks: Mark[] | null;
  now: DeckNow; desk: DeckDesk; live: MutableRefObject<Live | null>; loading: boolean; error: string; stemError: string | null;
  tell: (a: DeckAction) => void;
}

export function Deck({ n, song, loaded, bytes, marks, now, desk, live, loading, error, stemError, tell }: Props) {
  const { range, keyLock, quantize } = desk;
  const stems = Object.fromEntries(STEMS.map((s) => [s, desk[s] > 0.5])) as Record<StemName, boolean>;
  const off = !loaded;
  const bpm = marks ? bpmAt(marks, now.seconds) : null;
  const noStems = off || !!stemError;

  const setAll = (next: Record<StemName, boolean>) => {
    STEMS.forEach((s) => next[s] !== stems[s] && tell({ do: s, value: next[s] ? 1 : 0 }));
  };
  const only = (keep: StemName[]) => Object.fromEntries(STEMS.map((s) => [s, keep.includes(s)])) as Record<StemName, boolean>;

  return (
    <section className={`deck deck${n}`} aria-label={`Deck ${n}`}>
      <div className="deck-head">
        <span className="deck-n">{n}</span>
        <Cover path={loaded?.path ?? null} />
        <div className="deck-title">
          <b>{loading ? "Loading…" : song?.title ?? "No song loaded"}</b>
          <span>{song?.artist || (off ? "Double-click a song in the list" : "")}</span>
        </div>
        <b className="deck-key" style={{ color: keyColour(song?.key ?? null) }} title="Key">{wheel(song?.key ?? null)}</b>
        <span className="deck-left" title="Time left">{off ? "" : `-${clock(loaded.seconds - now.seconds)}`}</span>
      </div>
      <Overview song={loaded} bytes={bytes} live={live} tell={tell} />
      {error && <p className="bad" role="alert">{error}</p>}

      <div className="deck-body">
        <Platter song={loaded} marks={marks} now={now} live={live} tell={tell} />
        <div className="pads">
          <div className="hotcues" role="group" aria-label="Hot cues">
            {Array.from({ length: 8 }, (_, i) => {
              const c = loaded?.cues.find((x) => x.index === i);
              const colour = c && `rgb(${c.color.join()})`;
              return (
                <button key={i} disabled={!c} style={colour ? { borderColor: colour } : undefined} title={c ? `${c.name || `Cue ${i + 1}`} at ${clock(c.seconds)}` : `Cue ${i + 1} is empty`} onClick={() => c && tell({ do: "hotCue", value: c.seconds })}>
                  <i style={{ background: colour }}>{i + 1}</i><span>{c ? c.name || clock(c.seconds) : ""}</span>
                </button>
              );
            })}
          </div>
          <div className="loops" role="group" aria-label="Loops">
            {LOOPS.map(([beats, label]) => <button key={label} disabled={off || !bpm} title={`Loop ${label} beats`} onClick={() => tell({ do: "loopBeats", value: beats })}>{label}</button>)}
            <button disabled={!now.looping} aria-label="Half the loop" onClick={() => tell({ do: "loopScale", value: 0.5 })}>÷2</button>
            <button disabled={!now.looping} aria-label="Double the loop" onClick={() => tell({ do: "loopScale", value: 2 })}>×2</button>
            <button className={now.looping ? "on" : ""} disabled={!now.looping} onClick={() => tell({ do: "loopOff" })}>EXIT</button>
          </div>
          <div className="stems" role="group" aria-label="Stems">
            {STEMS.map((s) => <button key={s} className={`${s} ${stems[s] ? "on" : ""}`} disabled={noStems} aria-pressed={stems[s]} title="Right-click to hear only this" onClick={() => setAll({ ...stems, [s]: !stems[s] })} onContextMenu={(e) => { e.preventDefault(); setAll(only([s])); }}>{STEM_LABEL[s]}</button>)}
          </div>
          <div className="stem-more">
            <button disabled={noStems} onClick={() => setAll(only(["vocals"]))}>ACAPELLA</button>
            <button disabled={noStems} onClick={() => setAll(only(["drums", "bass", "other"]))}>INSTRUMENTAL</button>
            <button disabled={noStems} onClick={() => setAll(ALL)}>ALL</button>
            {!off && !stemError && now.stems < 1 && <span className="stem-wait" title="The part you hear is split first"><i style={{ width: `${now.stems * 100}%` }} />stems {Math.round(now.stems * 100)}%</span>}
            {stemError && <span className="bad" title={stemError}>stems do not work</span>}
          </div>
        </div>
        <div className="pitch">
          <button title="Tempo range" onClick={() => tell({ do: "range", value: RANGES[(RANGES.indexOf(range) + 1) % RANGES.length] })}>±{range}</button>
          <input className="upright" type="range" aria-label={`Deck ${n} tempo`} min={-range} max={range} step={0.05} disabled={off} value={(now.tempo - 1) * 100} onChange={(e) => tell({ do: "tempo", value: 1 + Number(e.target.value) / 100 })} onDoubleClick={() => tell({ do: "tempo", value: 1 })} />
        </div>
      </div>

      <div className="transport">
        <button className="cue" disabled={off} onPointerDown={() => tell({ do: "cueDown" })} onPointerUp={() => tell({ do: "cueUp" })} onPointerLeave={(e) => e.buttons && tell({ do: "cueUp" })}>CUE</button>
        <button className={`play ${now.playing ? "on" : ""}`} disabled={off} aria-label={now.playing ? "Pause" : "Play"} onClick={() => tell({ do: now.playing ? "pause" : "play" })}>▶ ❙❙</button>
        <button className={now.synced ? "on" : ""} disabled={off || !bpm} aria-pressed={now.synced} onClick={() => tell({ do: "sync", value: !now.synced })}>SYNC</button>
        {[-0.04, 0.04].map((v) => (
          <button key={v} className="nudge" disabled={off} title="Hold to push or pull the beat" aria-label={v < 0 ? "Pull back" : "Push forward"} onPointerDown={() => tell({ do: "bend", value: v })} onPointerUp={() => tell({ do: "bend", value: 0 })} onPointerLeave={(e) => e.buttons && tell({ do: "bend", value: 0 })}>{v < 0 ? "‹" : "›"}</button>
        ))}
        <button className={keyLock ? "on" : ""} aria-pressed={keyLock} title="Keep the pitch when the tempo changes" onClick={() => tell({ do: "keyLock", value: !keyLock })}>KEY LOCK</button>
        <button className={quantize ? "on" : ""} aria-pressed={quantize} title="Cues and loops land on the beat" onClick={() => tell({ do: "quantize", value: !quantize })}>QUANTIZE</button>
      </div>
    </section>
  );
}
