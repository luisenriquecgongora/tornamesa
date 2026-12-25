import { Knob } from "./Knob";
import type { DeckAction, DeckDesk, Desk, MixerAction } from "./live";

const KNOBS = [["trim", "GAIN"], ["high", "HI"], ["mid", "MID"], ["low", "LOW"], ["filter", "FILTER"]] as const;
const LIGHTS = 15;

/** A row of lights: green, then amber, then red just before the limit. */
export function Meter({ level }: { level: number }) {
  // 3 dB for each light, the top one at full level.
  const lit = level <= 0 ? 0 : Math.max(0, Math.min(LIGHTS, Math.ceil(LIGHTS + (20 * Math.log10(level)) / 3)));
  return <div className="meter" aria-hidden>{Array.from({ length: LIGHTS }, (_, i) => <i key={i} className={i < lit ? "lit" : ""} />)}</div>;
}

function Channel({ n, desk, level, phones, tell }: { n: number; desk: DeckDesk; level: number; phones: boolean; tell: (a: DeckAction) => void }) {
  return (
    <div className="channel" role="group" aria-label={`Channel ${n}`}>
      {KNOBS.map(([id, label]) => <Knob key={id} label={label} value={desk[id]} colour={id === "filter" ? "var(--amber)" : undefined} onChange={(v) => tell({ do: id, value: v })} />)}
      <button className={`phones ${desk.headphones ? "on" : ""}`} disabled={!phones} aria-pressed={desk.headphones} title={phones ? "Hear this deck in the headphones" : "Headphones need a sound card with 4 outputs"} onClick={() => tell({ do: "headphones", value: !desk.headphones })}>CUE {n}</button>
      <div className="fader">
        <input className="upright" type="range" aria-label={`Channel ${n} volume`} min={0} max={1} step={0.01} value={desk.fader} onChange={(e) => tell({ do: "fader", value: Number(e.target.value) })} />
        <Meter level={level} />
      </div>
    </div>
  );
}

interface Props { desk: Desk; levels: number[]; phones: boolean; tellDeck: (deck: number, a: DeckAction) => void; tell: (a: MixerAction) => void }

export function Mixer({ desk, levels, phones, tellDeck, tell }: Props) {
  return (
    <section className="mixer" aria-label="Mixer">
      <div className="channels">{[0, 1].map((i) => <Channel key={i} n={i + 1} desk={desk.decks[i]} level={levels[i]} phones={phones} tell={(a) => tellDeck(i, a)} />)}</div>
      <input className="crossfader" type="range" aria-label="Crossfader" min={-1} max={1} step={0.01} value={desk.crossfader} onChange={(e) => tell({ do: "crossfader", value: Number(e.target.value) })} onDoubleClick={() => tell({ do: "crossfader", value: 0 })} />
    </section>
  );
}
