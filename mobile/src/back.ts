import { useEffect, useRef } from "react";
import native from "../modules/zeno-link/src/ZenoLink";

/** What moves along with the phone's back gesture. Going back itself comes as a plain press of "back". */
export interface BackFollower {
  /** 0 to 1, as far as the finger is. */
  move: (progress: number) => void;
  /** Returns to its place. */
  cancel: () => void;
}

const followers: BackFollower[] = [];
/** What still stands this long after the press stays open, so it returns to its place. */
const LEFT_MS = 120;

native.addListener("back", ({ phase, progress }) => {
  const top = followers.at(-1);
  if (!top) return;
  if (phase === "move") top.move(progress);
  else if (phase === "cancel") top.cancel();
  else if (phase === "commit") {
    setTimeout(() => {
      if (followers.at(-1) === top) top.cancel();
    }, LEFT_MS);
  }
});

/** The last one that is `active` follows the gesture. */
export function useBackFollow(active: boolean, follower: BackFollower): void {
  const latest = useRef(follower);
  useEffect(() => {
    latest.current = follower;
  });
  useEffect(() => {
    if (!active) return;
    const entry: BackFollower = {
      move: (progress) => latest.current.move(progress),
      cancel: () => latest.current.cancel(),
    };
    followers.push(entry);
    native.followBack(true);
    return () => {
      followers.splice(followers.indexOf(entry), 1);
      native.followBack(followers.length > 0);
    };
  }, [active]);
}
