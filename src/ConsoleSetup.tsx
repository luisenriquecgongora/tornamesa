import { useEffect, useRef, useState } from "react";
import { consoleForget, consoleHeard, consoleLearn, consoleState } from "./liveApi";
import { DECK_JOBS, DESK_JOBS, HOW, jobsToTeach, type ConsoleNow } from "./live";

interface Props { name: string; ownMixer: boolean; close: () => void }

/** Teaches Tornamesa which control of a console does what. */
export function ConsoleSetup({ name, ownMixer, close }: Props) {
  const [now, setNow] = useState<ConsoleNow | null>(null);
  const [teaching, setTeaching] = useState<string | null>(null);
  const [moving, setMoving] = useState(false);
  const [error, setError] = useState("");
  /** What is still to come when teaching step by step. */
  const queue = useRef<string[]>([]);
  const all = jobsToTeach(ownMixer);
  const label = (id: string) => all.find((j) => j.id === id);

  const teach = (id: string | null) => {
    setTeaching(id);
    setMoving(false);
    consoleLearn(id ?? "").catch((e) => setError(String(e)));
  };
  const next = () => teach(queue.current.shift() ?? null);

  useEffect(() => {
    const look = setInterval(() => consoleState().then(setNow).catch(() => {}), 300);
    return () => { clearInterval(look); consoleLearn("").catch(() => {}); };
  }, []);
  useEffect(() => {
    if (!teaching) return;
    const look = setInterval(async () => {
      try {
        const heard = await consoleHeard();
        setMoving(heard === "moving");
        if (heard === "learned") { clearInterval(look); setNow(await consoleState()); next(); }
      } catch (e) { clearInterval(look); setError(String(e)); setTeaching(null); }
    }, 100);
    return () => clearInterval(look);
  }, [teaching]);

  const job = teaching ? label(teaching) : null;
  const known = new Set(now?.known);
  const left = all.filter((j) => !known.has(j.id)).map((j) => j.id);
  const button = (id: string, text: string) => (
    <button key={id} className={teaching === id ? "asking" : known.has(id) ? "on" : ""} title={known.has(id) ? "Known. Click to teach it again, right-click to forget it." : "Click, then use this control on the console"}
      onClick={() => { queue.current = []; teach(id); }} onContextMenu={(e) => { e.preventDefault(); consoleForget(id).then(consoleState).then(setNow).catch((x) => setError(String(x))); }}>{text}</button>
  );
  return (
    <div className="setup" role="dialog" aria-label="Console set-up">
      <div className="setup-head">
        <b>{name}</b>
        <span className={now?.heard ? "good" : "warn"}>{!now ? "Not connected" : now.heard ? `Connected, ${known.size} controls known` : "Connected, but it has sent nothing yet. Move any control."}</span>
        <span className="grow" />
        <button onClick={close}>DONE</button>
      </div>
      <div className="ask" aria-live="polite">
        {job ? (
          <>
            <b>{job.deck === null ? "" : `Deck ${job.deck + 1}: `}{job.label}</b>
            <span>{moving ? "Got it, keep going until the end, then let go…" : HOW[job.need]}</span>
            <button onClick={next}>SKIP</button>
            <button onClick={() => { queue.current = []; teach(null); }}>STOP</button>
          </>
        ) : (
          <>
            <span>{left.length ? "Tornamesa asks for one control at a time and remembers it for this console." : "Every control is known."}</span>
            {!!left.length && <button className="on" disabled={!now} onClick={() => { queue.current = left.slice(1); teach(left[0]); }}>TEACH STEP BY STEP</button>}
          </>
        )}
      </div>
      {error && <p className="bad" role="alert">{error}</p>}
      <div className="setup-jobs">
        {[0, 1].map((d) => <div key={d}><h3>Deck {d + 1}</h3>{DECK_JOBS.filter((j) => !ownMixer || !j.mixer).map((j) => button(`${d}.${j.id}`, j.label))}</div>)}
        <div><h3>Middle</h3>{DESK_JOBS.filter((j) => !ownMixer || !j.mixer).map((j) => button(j.id, j.label))}</div>
      </div>
    </div>
  );
}
