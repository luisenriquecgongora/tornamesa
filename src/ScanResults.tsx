import { formatBytes } from "./format";
import { KIND_LABEL, readyNow, share, topPlaylists, type Report } from "./scan";

function Bar({ label, n, total, tone }: { label: string; n: number; total: number; tone: string }) {
  return (
    <div className="bar">
      <span>{label}</span>
      <div className="track"><i className={tone} style={{ width: `${share(n, total)}%` }} /></div>
      <b>{n.toLocaleString()}</b>
    </div>
  );
}

export function ScanResults({ r }: { r: Report }) {
  const t = r.tracks;
  return (
    <div className="results">
      <div className="figures">
        <div><b>{t.toLocaleString()}</b><span>tracks · {formatBytes(r.bytes)}</span></div>
        <div><b className="good">{readyNow(r).toLocaleString()}</b><span>beat grid ready now</span></div>
        <div><b className="warn">{r.gridFrom.analysis.toLocaleString()}</b><span>need Tornamesa's analysis</span></div>
        <div><b className={r.unplayable ? "bad" : "good"}>{r.unplayable.toLocaleString()}</b><span>won't play on the XDJ-XZ</span></div>
      </div>
      <p className="muted">
        {r.byExt.map(([e, n]) => `${n.toLocaleString()} ${e.toUpperCase()}`).join(" · ")} · scanned in {r.seconds.toFixed(1)} s
      </p>

      <h3>Beat grid from</h3>
      <Bar label="Serato" n={r.gridFrom.serato} total={t} tone="teal" />
      <Bar label="rekordbox" n={r.gridFrom.rekordbox} total={t} tone="blue" />
      <Bar label="Own analysis" n={r.gridFrom.analysis} total={t} tone="amber" />
      <h3>Cue points from</h3>
      <Bar label="Serato" n={r.cuesFrom.serato} total={t} tone="teal" />
      <Bar label="rekordbox" n={r.cuesFrom.rekordbox} total={t} tone="blue" />
      <Bar label="No cues" n={r.cuesFrom.none} total={t} tone="grey" />
      <p className="muted">{r.cuePoints.toLocaleString()} cue points carried over · Serato library {r.seratoLibrary.toLocaleString()} tracks · rekordbox XML {r.rekordboxMatched.toLocaleString()} of {r.rekordboxTracks.toLocaleString()} found</p>

      {r.unplayable > 0 && (
        <>
          <h3>Won't play on the XDJ-XZ</h3>
          <ul className="reasons">{r.unplayableReasons.map(([why, n]) => <li key={why}><b>{n}</b> {why}</li>)}</ul>
          <p className="muted">Tornamesa never converts your files. Export these again as 16 or 24-bit WAV at 44.1 or 48 kHz if you want them on the player.</p>
          <details>
            <summary>Show files ({Math.min(r.problems.length, r.unplayable)} listed)</summary>
            <ul className="files">{r.problems.filter((p) => !p.playable).map((p) => <li key={p.path}>{p.path} <span className="muted">— {p.note}</span></li>)}</ul>
          </details>
        </>
      )}

      <h3>Playlists on the drive ({r.playlists.length})</h3>
      <table>
        <thead><tr><th>Playlist</th><th>Kind</th><th>Tracks</th><th>Missing</th></tr></thead>
        <tbody>
          {topPlaylists(r.playlists).map((p) => (
            <tr key={p.kind + p.name}><td>{p.name}</td><td>{KIND_LABEL[p.kind]}</td><td>{p.tracks}</td><td className={p.missing ? "warn" : "muted"}>{p.missing}</td></tr>
          ))}
        </tbody>
      </table>
      <p className="muted">The biggest of each kind are shown. "Missing" are crate or playlist entries whose file is not on the drive.</p>
    </div>
  );
}
