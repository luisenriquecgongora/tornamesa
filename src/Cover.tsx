import { useEffect, useState } from "react";
import { readCover } from "./liveApi";

/** Covers already read, newest last. "" means the song has none. */
const known = new Map<string, string>();
const KEEP = 300;

async function cover(path: string): Promise<string> {
  const have = known.get(path);
  if (have !== undefined) return have;
  const data = await readCover(path).catch(() => new ArrayBuffer(0));
  const url = data.byteLength ? URL.createObjectURL(new Blob([data])) : "";
  known.set(path, url);
  if (known.size > KEEP) {
    const [oldest, old] = known.entries().next().value!;
    known.delete(oldest);
    if (old) URL.revokeObjectURL(old);
  }
  return url;
}

export function Cover({ path }: { path: string | null }) {
  const [url, setUrl] = useState("");
  useEffect(() => {
    let gone = false;
    setUrl("");
    // Rows that only fly past while scrolling are not worth reading.
    const wait = setTimeout(() => path && cover(path).then((u) => !gone && setUrl(u)), 80);
    return () => { gone = true; clearTimeout(wait); };
  }, [path]);
  return <span className="cover">{url && <img src={url} alt="" onError={() => setUrl("")} />}</span>;
}
