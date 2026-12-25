import { useCallback, useContext, useEffect, useRef } from "react";
import { Animated, Easing } from "react-native";
import { BUSY, CURIOUS, GLANCES, REST, SMILE, WINK, type Pose } from "./logic/gaze";
import { EASE, Resting, useReducedMotion } from "./motion";

/** How the mark lives, after the console's `ZenoLogo.tsx`. JS only picks the next move; the native side plays it. */

const SHUT = 0.08;
const REACTIONS = ["orbit", "wink", "curious"] as const;
type Reaction = (typeof REACTIONS)[number];
/** Stiffness and damping of each part. */
const LOOK = [150, 18] as const;
const BODY = [170, 14] as const;
const HOP = [150, 12] as const;
const SPIN = [52, 11] as const;
const LID = [420, 26] as const;
const FACE = [180, 18] as const;

function createValues() {
  const eye = (i: 0 | 1) => {
    const at = REST.eyes[i];
    return {
      x: new Animated.Value(at.x),
      y: new Animated.Value(at.y),
      tilt: new Animated.Value(at.tilt),
      wide: new Animated.Value(at.wide),
      tall: new Animated.Value(at.tall),
      lid: new Animated.Value(1),
    };
  };
  return {
    eyes: [eye(0), eye(1)] as const,
    /** Rounds of the crescent. */
    turn: new Animated.Value(0),
    sway: new Animated.Value(0),
    lean: new Animated.Value(0),
    float: new Animated.Value(0),
    hop: new Animated.Value(0),
    wide: new Animated.Value(1),
    tall: new Animated.Value(1),
    smile: new Animated.Value(0),
  };
}
type Values = ReturnType<typeof createValues>;
export type EyeValues = Values["eyes"][number];

const spring = (
  value: Animated.Value,
  toValue: number,
  [stiffness, damping]: readonly [number, number],
  velocity?: number,
) => Animated.spring(value, { toValue, stiffness, damping, mass: 1, velocity, useNativeDriver: true });

function look(v: Values, to: Pose): void {
  const moves = [spring(v.lean, to.lean, LOOK)];
  v.eyes.forEach((eye, i) => {
    const at = to.eyes[i === 0 ? 0 : 1];
    for (const key of ["x", "y", "tilt", "wide", "tall"] as const) moves.push(spring(eye[key], at[key], LOOK));
  });
  Animated.parallel(moves).start();
}

function lids(v: Values, left: number, right: number): void {
  Animated.parallel([spring(v.eyes[0].lid, left, LID), spring(v.eyes[1].lid, right, LID)]).start();
}

/** Squeezes the ball for a moment and lets it jump. */
function bounce(v: Values, strength: number): void {
  Animated.parallel([
    spring(v.wide, 1, BODY, 2.8 * strength),
    spring(v.tall, 1, BODY, -2.4 * strength),
    spring(v.hop, 0, HOP, -90 * strength),
  ]).start();
}

/** Timeouts that end together. */
function createTimers() {
  const pending = new Set<ReturnType<typeof setTimeout>>();
  return {
    after(ms: number, run: () => void): void {
      const id = setTimeout(() => {
        pending.delete(id);
        run();
      }, ms);
      pending.add(id);
    },
    clear(): void {
      pending.forEach(clearTimeout);
      pending.clear();
    },
  };
}

type Timers = ReturnType<typeof createTimers>;

function blink(v: Values, timers: Timers): void {
  lids(v, SHUT, SHUT);
  timers.after(105, () => lids(v, 1, 1));
}

/** A sine wave that the native side repeats without JS. */
const wave = (value: Animated.Value, height: number, duration: number) =>
  Animated.loop(
    Animated.timing(value, {
      toValue: height,
      duration,
      easing: (t) => Math.sin(t * 2 * Math.PI),
      useNativeDriver: true,
    }),
  );

interface MarkState {
  busy: boolean;
  off: boolean;
  happy: boolean;
  floats: boolean;
}

export function useMarkMotion({ busy, off, happy, floats }: MarkState): { values: Values; poke: () => void } {
  const still = useReducedMotion();
  const resting = useContext(Resting);
  const kept = useRef<Values | null>(null);
  const v = (kept.current ??= createValues());
  const reaction = useRef(createTimers()).current;
  const reacting = useRef(false);
  const pokes = useRef(0);
  const awake = !still && !off && !resting;

  const react = useCallback(
    (kind: Reaction) => {
      reaction.clear();
      reacting.current = true;
      lids(v, 1, 1);
      spring(v.smile, kind === "orbit" ? 1 : 0, FACE).start();
      const end = () => {
        reacting.current = false;
        look(v, REST);
      };
      switch (kind) {
        case "orbit":
          look(v, SMILE);
          bounce(v, 1);
          spring(v.turn, 1, SPIN).start(({ finished }) => {
            if (finished) v.turn.setValue(0);
          });
          reaction.after(920, () => spring(v.smile, 0, FACE).start());
          reaction.after(1150, end);
          break;
        case "wink":
          look(v, WINK);
          bounce(v, 0.8);
          lids(v, 1, SHUT);
          reaction.after(340, () => lids(v, 1, 1));
          reaction.after(560, end);
          break;
        case "curious":
          look(v, CURIOUS[0]);
          bounce(v, 0.4);
          reaction.after(420, () => look(v, CURIOUS[1]));
          reaction.after(550, () => blink(v, reaction));
          reaction.after(920, end);
          break;
      }
    },
    [v, reaction],
  );
  const poke = useCallback(() => {
    if (awake && !busy) react(REACTIONS[pokes.current++ % REACTIONS.length] ?? "orbit");
  }, [awake, busy, react]);

  useEffect(() => {
    if (!awake || !busy) return;
    const round = Animated.loop(
      Animated.timing(v.turn, { toValue: 1, duration: 1500, easing: Easing.linear, useNativeDriver: true }),
    );
    round.start();
    return () => {
      round.stop();
      // Finishes the round instead of snapping back.
      v.turn.stopAnimation((at) =>
        Animated.timing(v.turn, {
          toValue: at > 0.6 ? 2 : 1,
          duration: 520,
          easing: EASE,
          useNativeDriver: true,
        }).start(({ finished }) => {
          if (finished) v.turn.setValue(0);
        }),
      );
    };
  }, [awake, busy, v]);

  useEffect(() => {
    if (!awake || !floats) return;
    const waves = [wave(v.float, 1.6, 3800), wave(v.sway, 4.5, 8700)];
    waves.forEach((w) => w.start());
    return () => {
      waves.forEach((w) => w.stop());
      for (const value of [v.float, v.sway]) spring(value, 0, LOOK).start();
    };
  }, [awake, floats, v]);

  useEffect(() => {
    if (!awake) return;
    const timers = createTimers();
    const blinkNow = () => {
      if (!reacting.current) {
        blink(v, timers);
        const twice = Math.random() < 0.24;
        if (twice) timers.after(210, () => blink(v, timers));
      }
      timers.after(2900 + Math.random() * 3400, blinkNow);
    };
    timers.after(2800 + Math.random() * 2500, blinkNow);
    let side = 0;
    const sweep = () => {
      look(v, BUSY[side++ % 2 === 0 ? 0 : 1]);
      timers.after(1200, sweep);
    };
    const glance = () => {
      if (!reacting.current) look(v, GLANCES[Math.floor(Math.random() * GLANCES.length)] ?? REST);
      timers.after(1300 + Math.random() * 1100, () => {
        if (!reacting.current) look(v, REST);
      });
      timers.after(5500 + Math.random() * 4500, glance);
    };
    if (busy) sweep();
    else timers.after(3000 + Math.random() * 2500, glance);
    return () => {
      timers.clear();
      reaction.clear();
      reacting.current = false;
      lids(v, 1, 1);
      spring(v.smile, 0, FACE).start();
      look(v, REST);
    };
  }, [awake, busy, v, reaction]);

  useEffect(() => {
    if (!happy || off || resting) return;
    if (!still) {
      react("orbit");
      return;
    }
    v.smile.setValue(1);
    return () => v.smile.setValue(0);
  }, [happy, off, resting, still, react, v]);

  return { values: v, poke };
}
