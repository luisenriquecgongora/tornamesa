import { useEffect, useRef, useState } from "react";
import { checkDrive, onPrepareProgress, prepareDrive, stopPreparing } from "./api";
import type { Mode } from "./drives";
import { outcome, plan, timeLeft, withoutGrid, type DriveCheck, type PrepareReport } from "./prepare";
import type { Report as ScanReport } from "./scan";

interface Props { scan: ScanReport; folder: string; mode: Mode; rbXml: string; onBusy: (busy: boolean) => void }

/** Step 4: says what will be written, asks for a yes, writes it, and says what happened. */
export function PreparePanel({ scan, folder, mode, rbXml, onBusy }: Props) {
  const [check, setCheck] = useState<DriveCheck | null>(null);
  const [error, setError] = useState("");
  const [beats, setBeats] = useState(false);
  const [replace, setReplace] = useState(false);
  const [progress, setProgress] = useState<[number, number] | null>(null);
  const [stopping, setStopping] = useState(false);
  const [done, setDone] = useState<PrepareReport | null>(null);
  const started = useRef(0);

  const look = () => { checkDrive(folder).then(setCheck).catch((e) => setError(String(e))); };
  useEffect(look, [folder]);
  useEffect(() => {
    // Tracks finish in parallel, so events can arrive out of order.
    const off = onPrepareProgress((d, t) => setProgress((p) => (p ? [Math.max(p[0], d), t] : p)));
    return () => { off.then((f) => f()); };
  }, []);

  const run = () => {
    setError("");
    setDone(null);
    setStopping(false);
    setProgress([0, 0]);
    started.current = Date.now();
    onBusy(true);
    prepareDrive(folder, mode, rbXml, beats, replace)
      .then(setDone)
      .catch((e) => setError(String(e)))
      .finally(() => { setProgress(null); setReplace(false); onBusy(false); look(); });
  };
  const stop = () => { setStopping(true); stopPreparing().catch((e) => setError(String(e))); };

  const missing = withoutGrid(scan);
  const left = progress ? timeLeft(progress[0], progress[1], (Date.now() - started.current) / 1000) : "";
  return (
    <section>
      <h2>4. Prepare the drive</h2>
      {check?.refused && <p className="bad">{check.refused}</p>}
      {check?.warning && !check.refused && <p className="warn">{check.warning}</p>}
      {check && !check.refused && !progress && !done && (
        <div className="form">
          <ul className="plan">{plan(scan, check, beats).map((l) => <li key={l}>{l}</li>)}</ul>
          {missing > 0 && (
            <label className="tick"><input type="checkbox" checked={beats} onChange={(e) => setBeats(e.target.checked)} />
              <span>Find the beats of tracks with no grid. You can stop at any time and continue later.</span>
            </label>
          )}
          {check.existing && (
            <label className="tick"><input type="checkbox" checked={replace} onChange={(e) => setReplace(e.target.checked)} />
              <span className="warn">This drive already has a rekordbox or Tornamesa export. Replace its track list and playlists.</span>
            </label>
          )}
          <button className="primary" disabled={scan.tracks === scan.unplayable || (check.existing && !replace)} onClick={run}>Prepare the drive</button>
        </div>
      )}
      {progress && (
        <div className="form" aria-live="polite">
          <progress value={progress[1] ? progress[0] : undefined} max={progress[1] || undefined} aria-label="Preparing the drive" />
          <p>{progress[0].toLocaleString()} of {progress[1].toLocaleString()} tracks{left && ` · ${left}`}</p>
          <p className="muted">Keep Tornamesa open and the drive plugged in.</p>
          <button disabled={stopping} onClick={stop}>{stopping ? "Stopping…" : "Stop"}</button>
        </div>
      )}
      {error && <p className="bad" role="alert">{error}</p>}
      {done && (
        <div className="form">
          <h3 className="good">The drive is ready</h3>
          <ul className="plan">{outcome(done).map((l) => <li key={l}>{l}</li>)}</ul>
          {done.failures.length > 0 && (
            <details>
              <summary className="warn">Problems with some files ({done.failures.length}{done.failures.length >= 300 ? " or more" : ""})</summary>
              <ul className="files">{done.failures.map((f) => <li key={f.path + f.note}>{f.path} <span className="muted">— {f.note}</span></li>)}</ul>
            </details>
          )}
          <p>Eject the drive safely before you unplug it, then plug it into the player.</p>
          <button onClick={() => setDone(null)}>Prepare again</button>
        </div>
      )}
    </section>
  );
}
