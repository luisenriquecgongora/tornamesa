import { useEffect, useRef, useState, type MutableRefObject } from "react";
import { Knob } from "./Knob";
import { PADS, type PadSound, type Song } from "./live";
import { loadPad, tellPad } from "./liveApi";

const BANKS = ["A", "B", "C", "D"];
type Bank = (PadSound | null)[];
const KEPT = "tornamesa.pads";
const nothing = (): Bank[] => BANKS.map(() => Array<PadSound | null>(PADS).fill(null));
function kept(): Bank[] {
  try {
    const b = JSON.parse(localStorage.getItem(KEPT) ?? "") as Bank[];
    return b.length === BANKS.length && b.every((x) => x.length === PADS) ? b : nothing();
  } catch { return nothing(); }
}

export interface SamplerHandle { hit: (pad: number) => void }
interface Props {
  handle: MutableRefObject<SamplerHandle | null>; sound: boolean; on: boolean[]; volume: number;
  chosen: () => Song | undefined; turnOn: () => Promise<boolean>; setVolume: (v: number) => void; onError: (e: string) => void;
}

/** Pads for short sounds. An empty pad takes the song chosen in the list. */
export function Sampler({ handle, sound, on, volume, chosen, turnOn, setVolume, onError }: Props) {
  const [banks, setBanks] = useState(kept);
  const [bank, setBank] = useState(0);
  const pads = banks[bank];
  const latest = useRef(pads);
  latest.current = pads;

  const put = (i: number, p: PadSound | null) => {
    setBanks((all) => {
      const next = all.map((b, n) => (n === bank ? b.map((x, k) => (k === i ? p : x)) : b));
      localStorage.setItem(KEPT, JSON.stringify(next));
      return next;
    });
  };
  const load = (i: number, p: PadSound) => loadPad(i, p.path).then(() => tellPad(i, { do: "loop", value: p.round }));

  // The engine holds one bank: fill it when the sound comes on and when another bank is chosen.
  const shown = useRef(bank);
  useEffect(() => {
    // Pads are empty when the sound comes on. Clearing them then could wipe a sound that is just arriving.
    const other = shown.current !== bank;
    shown.current = bank;
    if (!sound) return;
    latest.current.forEach((p, i) => {
      if (p) load(i, p).catch((e) => onError(`${p.name}: ${e}`));
      else if (other) tellPad(i, { do: "clear" }).catch(() => {});
    });
  }, [sound, bank]);

  const hit = async (i: number) => {
    const p = latest.current[i];
    if (p) {
      if (!sound) return void turnOn();
      return tellPad(i, { do: "hit" }).catch((e) => onError(String(e)));
    }
    const song = chosen();
    if (!song) return onError("Choose a sound in the list first, then click an empty pad.");
    if (!sound && !(await turnOn())) return;
    const next = { path: song.path, name: song.title, round: false };
    load(i, next).then(() => put(i, next)).catch((e) => onError(`${song.title}: ${e}`));
  };
  handle.current = { hit: (i) => { if (latest.current[i]) hit(i); } };

  return (
    <section className="sampler" aria-label="Sampler">
      <b>SAMPLER</b>
      <div className="banks">{BANKS.map((b, i) => <button key={b} className={i === bank ? "on" : ""} aria-label={`Bank ${b}`} onClick={() => setBank(i)}>{b}</button>)}</div>
      {pads.map((p, i) => (
        <div key={i} className={`pad ${on[i] && p ? "sounds" : ""} ${p ? "" : "free"}`}>
          <button title={p ? p.path : "Choose a sound in the list, then click here"} onPointerDown={() => hit(i)} onKeyDown={(e) => { if (e.key === "Enter" || e.key === " ") hit(i); }}>{p ? p.name : "+"}</button>
          {p && <button className={`round ${p.round ? "on" : ""}`} aria-pressed={p.round} aria-label={`Repeat ${p.name}`} title="Repeat until hit again" onClick={() => { put(i, { ...p, round: !p.round }); tellPad(i, { do: "loop", value: !p.round }).catch(() => {}); }}>↻</button>}
          {p && <button className="round" aria-label={`Take ${p.name} off the pad`} title="Take off this pad" onClick={() => { put(i, null); tellPad(i, { do: "clear" }).catch(() => {}); }}>×</button>}
        </div>
      ))}
      <button title="Stop every pad" onClick={() => pads.forEach((_, i) => tellPad(i, { do: "stop" }).catch(() => {}))}>STOP</button>
      <Knob label="VOLUME" min={0} home={0.8} value={volume} onChange={setVolume} />
    </section>
  );
}
