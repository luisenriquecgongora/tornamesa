import { useEffect, useState } from "react";
import { listDrives } from "./api";
import { MODES, SUPPORT, sortDrives, type Drive, type Mode } from "./drives";
import { formatBytes } from "./format";
import { DeckLogo } from "./Logo";

export default function App() {
  const [drives, setDrives] = useState<Drive[] | null>(null);
  const [error, setError] = useState("");
  const [picked, setPicked] = useState<string>("");
  const [mode, setMode] = useState<Mode>("mixed");

  const refresh = () => {
    setError("");
    listDrives()
      .then((d) => {
        const sorted = sortDrives(d);
        setDrives(sorted);
        setPicked((p) => p || sorted.find((x) => x.support !== "none")?.mount || "");
      })
      .catch((e) => setError(String(e)));
  };
  useEffect(refresh, []);

  return (
    <div className="app">
      <header>
        <DeckLogo />
        <h1>Tornamesa</h1>
        <p>Get a music drive ready for Pioneer DJ players, with no laptop at the booth.</p>
      </header>

      <section>
        <div className="row"><h2>1. Pick the music drive</h2><button onClick={refresh}>Refresh</button></div>
        {error && <p className="bad">{error}</p>}
        {!drives && !error && <p className="muted">Looking for drives…</p>}
        <div className="drives">
          {drives?.map((d) => {
            const s = SUPPORT[d.support];
            return (
              <button key={d.mount} className={`drive ${picked === d.mount ? "on" : ""}`} disabled={d.support === "none"} onClick={() => setPicked(d.mount)}>
                <b>{d.mount} {d.name || "Drive"}</b>
                <span className="muted">{d.fileSystem} · {formatBytes(d.total)} · {formatBytes(d.free)} free</span>
                <span className={s.tone}>{s.label}</span>
                <small className="muted">{s.detail}</small>
                {d.hasPioneer && <small>Has a PIONEER folder already.</small>}
              </button>
            );
          })}
        </div>
      </section>

      <section>
        <h2>2. Choose how to prepare it</h2>
        <div className="modes">
          {MODES.map((m) => (
            <label key={m.id} className={`mode ${mode === m.id ? "on" : ""}`}>
              <input type="radio" name="mode" checked={mode === m.id} onChange={() => setMode(m.id)} />
              <b>{m.title}</b>
              <span className="muted">{m.detail}</span>
            </label>
          ))}
        </div>
      </section>

      <section>
        <h2>3. Prepare</h2>
        <p className="muted">Coming in the next versions: scan the tracks on {picked || "the drive"}, then write the PIONEER folder. Your music files are never moved, copied or changed.</p>
        <button className="primary" disabled>Prepare {picked}</button>
      </section>
    </div>
  );
}
