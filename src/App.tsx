import { useEffect, useRef, useState } from "react";
import { listDrives, onScanProgress, scanFolder } from "./api";
import { defaultFolder, type Report } from "./scan";
import { ScanResults } from "./ScanResults";
import { PreparePanel } from "./PreparePanel";
import { MODES, SUPPORT, sortDrives, type Drive, type Mode } from "./drives";
import { formatBytes } from "./format";
import { LiveView } from "./LiveView";
import { TitleBar } from "./TitleBar";
import { Macros } from "./Macros";
import { keepAs, kept, type OwnCrate } from "./crates";
import type { Library } from "./live";

export default function App() {
  const [drives, setDrives] = useState<Drive[] | null>(null);
  const [error, setError] = useState("");
  const [picked, setPicked] = useState<string>("");
  const [mode, setMode] = useState<Mode>("mixed");
  const [folder, setFolder] = useState("");
  const [rbXml, setRbXml] = useState("");
  const [busy, setBusy] = useState<[number, number] | null>(null);
  const [report, setReport] = useState<Report | null>(null);
  const [writing, setWriting] = useState(false);
  const [view, setView] = useState<"prepare" | "macros" | "play">("play");
  const [library, setLibrary] = useState<{ songs: Library["songs"]; folder: string } | null>(null);
  const [own, setOwn] = useState<OwnCrate[]>(() => kept("crates", []));
  const [reads, setReads] = useState(0);

  useEffect(() => { if (picked) setFolder(defaultFolder(picked)); }, [picked]);
  // A scan only describes the choices it was made with.
  useEffect(() => setReport(null), [folder, mode, rbXml]);
  useEffect(() => {
    const off = onScanProgress((done, total) => setBusy([done, total]));
    return () => { off.then((f) => f()); };
  }, []);

  const xml = mode === "mixed" ? rbXml : "";
  const locked = !!busy || writing;
  const scan = () => {
    setError("");
    setReport(null);
    setBusy([0, 0]);
    scanFolder(folder, mode, xml)
      .then(setReport)
      .catch((e) => setError(String(e)))
      .finally(() => setBusy(null));
  };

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

  const playing = useRef(false);
  const tabs = (
    <div className="tabs" role="tablist">
      {([["play", "PLAY"], ["macros", "MACROS"], ["prepare", "PREPARE USB"]] as const).map(([id, label]) => (
        <button key={id} role="tab" aria-selected={view === id} disabled={locked} onClick={() => setView(id)}>{label}</button>
      ))}
    </div>
  );
  const bar = <TitleBar playing={() => playing.current || writing}>{tabs}</TitleBar>;

  return (
    <div className="window">
      {bar}
      {/* Stays alive behind the other screen: preparing a drive must not stop the music. */}
      <LiveView startFolder={folder} playing={playing} hidden={view !== "play"} own={own} setOwn={(o) => { setOwn(o); keepAs("crates", o); }} refresh={reads} onLibrary={(l, f) => setLibrary({ songs: l.songs, folder: f })} />
      <Macros hidden={view !== "macros"} library={library} own={own} setOwn={(o) => { setOwn(o); keepAs("crates", o); }} reload={() => { setOwn(kept("crates", [])); setReads((r) => r + 1); }} />
      <div className="page" hidden={view !== "prepare"}><div className="app">
      <header>
        <h1>Prepare a USB drive</h1>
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
              <button key={d.mount} className={`drive ${picked === d.mount ? "on" : ""}`} disabled={d.support === "none" || locked} onClick={() => setPicked(d.mount)}>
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
              <input type="radio" name="mode" disabled={locked} checked={mode === m.id} onChange={() => setMode(m.id)} />
              <b>{m.title}</b>
              <span className="muted">{m.detail}</span>
            </label>
          ))}
        </div>
      </section>

      <section>
        <h2>3. Scan the tracks</h2>
        <div className="form">
          <label>Music folder<input id="folder" disabled={locked} value={folder} onChange={(e) => setFolder(e.target.value)} /></label>
          {mode === "mixed" && (
            <label>rekordbox XML (optional)
              <input id="rbxml" disabled={locked} placeholder="rekordbox: File > Export Collection in xml format" value={rbXml} onChange={(e) => setRbXml(e.target.value)} />
            </label>
          )}
          <button className="primary" disabled={!folder || locked} onClick={scan}>{busy ? "Scanning…" : "Scan"}</button>
        </div>
        {busy && busy[1] > 0 && <progress value={busy[0]} max={busy[1]} />}
        <p className="muted">Read-only: nothing on the drive changes until you say so in step 4.</p>
        {report && <ScanResults r={report} />}
      </section>

      {report && report.tracks > 0 && (
        <PreparePanel scan={report} folder={folder} mode={mode} rbXml={xml} onBusy={setWriting} />
      )}
    </div></div></div>
  );
}
