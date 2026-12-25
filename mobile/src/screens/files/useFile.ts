import { useEffect, useState } from "react";
import link from "../../../modules/zeno-link/src/ZenoLink";

export const FETCH_MS = 60_000;

/** Pictures asked for so far, by path. They never change on the computer. */
const fetched = new Map<string, Promise<string>>();
function fetchOnce(path: string): Promise<string> {
  const known = fetched.get(path);
  if (known) return known;
  const file = link.fetchFile(path, FETCH_MS);
  fetched.set(path, file);
  file.catch(() => fetched.delete(path));
  return file;
}

export interface RemoteFile {
  uri: string | null;
  failed: boolean;
  retry: () => void;
  /** The address no longer works: the phone's cache dropped the file. Fetches it once more, then gives up. */
  lost: () => void;
}
/** A picture on the computer, fetched when it is first shown. `path` null: nothing to fetch. */
export function useFile(path: string | null): RemoteFile {
  const [uri, setUri] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  const [tries, setTries] = useState(0);
  const [losses, setLosses] = useState(0);
  useEffect(() => {
    if (!path) return;
    let current = true;
    setFailed(false);
    setUri(null);
    fetchOnce(path).then(
      (next) => current && setUri(next),
      () => current && setFailed(true),
    );
    return () => {
      current = false;
    };
  }, [path, tries]);
  const again = () => {
    if (path) fetched.delete(path);
    setTries((n) => n + 1);
  };
  return {
    uri,
    failed,
    retry: () => {
      setLosses(0);
      again();
    },
    lost: () => {
      setLosses((n) => n + 1);
      if (losses > 0) setFailed(true);
      else again();
    },
  };
}
