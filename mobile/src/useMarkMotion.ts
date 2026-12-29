import { useCallback, useContext, useEffect, useRef, useState } from "react";
import { Animated, Easing } from "react-native";
import {
  CURIOUS, QUIET_TILT, REST, SMILE, TSUN_HMPH, TSUN_PEEK, WINK,
  glancesFor, restFor, watching, type Pose,
} from "./logic/gaze";
import type { LogoMaterial, LogoPersonality, LogoStyle } from "./logo/logoStyle.ts";
import { Resting, useReducedMotion } from "./motion";

/** How the mark lives, after the console's `ZenoLogo.tsx`. JS only picks the next move; the native side plays it. */

const SHUT = 0.08;
const REACTIONS = ["orbit", "wink", "curious"] as const;
type Reaction = (typeof REACTIONS)[number];
type SpringSpec = readonly [stiffness: number, damping: number];

const PERSONALITY_TUNING: Record<LogoPersonality, {
  look: SpringSpec; body: SpringSpec; hop: SpringSpec; spin: SpringSpec; lid: SpringSpec;
  writeMs: number; floatAmp: number; floatMs: number;
  blinkBase: number; blinkSpan: number; blinkHold: number; doubleChance: number;
  glanceBase: number; glanceSpan: number; glanceHold: number; restLid: number;
}> = {
  classic: {
    look: [150, 18], body: [170, 14], hop: [150, 12], spin: [52, 11], lid: [420, 26],
    writeMs: 2200, floatAmp: 1.6, floatMs: 3800,
    blinkBase: 2900, blinkSpan: 3400, blinkHold: 105, doubleChance: 0.24,
    glanceBase: 5500, glanceSpan: 4500, glanceHold: 1600, restLid: 1,
  },
  lively: {
    look: [220, 15], body: [210, 10.5], hop: [210, 10], spin: [66, 10], lid: [500, 24],
    writeMs: 1800, floatAmp: 2.3, floatMs: 2500,
    blinkBase: 1900, blinkSpan: 2200, blinkHold: 90, doubleChance: 0.46,
    glanceBase: 3200, glanceSpan: 2600, glanceHold: 1100, restLid: 1,
  },
  quiet: {
    look: [80, 18], body: [110, 18], hop: [100, 16], spin: [32, 11], lid: [220, 24],
    writeMs: 2750, floatAmp: 1.1, floatMs: 5200,
    blinkBase: 4600, blinkSpan: 3800, blinkHold: 175, doubleChance: 0.08,
    glanceBase: 7200, glanceSpan: 4800, glanceHold: 2400, restLid: 0.92,
  },
  tsundere: {
    look: [205, 19], body: [200, 13.5], hop: [185, 12], spin: [60, 11], lid: [460, 26],
    writeMs: 2000, floatAmp: 1.3, floatMs: 4000,
    blinkBase: 3200, blinkSpan: 3200, blinkHold: 100, doubleChance: 0.16,
    glanceBase: 4200, glanceSpan: 3400, glanceHold: 1300, restLid: 0.9,
  },
};

const MATERIAL_BOUNCE: Record<LogoMaterial, { jiggle: number; dampScale: number }> = {
  fur: { jiggle: 1, dampScale: 1 },
  smooth: { jiggle: 0.92, dampScale: 1.05 },
  metal: { jiggle: 0.48, dampScale: 1.25 },
  slime: { jiggle: 1.5, dampScale: 0.62 },
  mecha: { jiggle: 0.45, dampScale: 1.28 },
};

const FACE: SpringSpec = [180, 18];
const ARMOR: SpringSpec = [260, 22];

function createValues() {
  const eye = (i: 0 | 1) => {
    const at = REST.eyes[i];
    return {
      x: new Animated.Value(at.x),
      y: new Animated.Value(at.y),
      tilt: new Animated.Value(at.tilt),
      wide: new Animated.Value(at.wide),
      lid: new Animated.Value(1),
    };
  };
  return {
    eyes: [eye(0), eye(1)] as const,
    head: {
      tx: new Animated.Value(REST.head.tx),
      ty: new Animated.Value(REST.head.ty),
      deg: new Animated.Value(REST.head.deg),
      sx: new Animated.Value(REST.head.sx),
      sy: new Animated.Value(REST.head.sy),
      microX: new Animated.Value(REST.head.eyeMicroX),
      microY: new Animated.Value(REST.head.eyeMicroY),
      worry: new Animated.Value(0),
    },
    armorShell: new Animated.Value(0),
    armorFace: new Animated.Value(0),
    /** Rounds of the line. */
    turn: new Animated.Value(0),
    /** 0 to 1: one round of writing the line; it stands complete at both ends. */
    write: new Animated.Value(0),
    float: new Animated.Value(0),
    hop: new Animated.Value(0),
    wide: new Animated.Value(1),
    tall: new Animated.Value(1),
    smile: new Animated.Value(0),
  };
}
type Values = ReturnType<typeof createValues>;
export type EyeValues = Values["eyes"][number];
export type HeadValues = Values["head"];

const spring = (
  value: Animated.Value,
  toValue: number,
  [stiffness, damping]: SpringSpec,
  velocity?: number,
) => Animated.spring(value, { toValue, stiffness, damping, mass: 1, velocity, useNativeDriver: true });

function look(v: Values, to: Pose, spec: SpringSpec): void {
  const moves: Animated.CompositeAnimation[] = [];
  const worry = to.worry ?? 0;
  v.eyes.forEach((eye, i) => {
    const at = to.eyes[i === 0 ? 0 : 1];
    moves.push(
      spring(eye.x, at.x, spec),
      spring(eye.y, at.y, spec),
      spring(eye.tilt, at.tilt + (i ? -17 : 17) * worry, spec),
      spring(eye.wide, at.wide, spec),
    );
  });
  moves.push(
    spring(v.head.tx, to.head.tx, spec),
    spring(v.head.ty, to.head.ty, spec),
    spring(v.head.deg, to.head.deg, spec),
    spring(v.head.sx, to.head.sx, spec),
    spring(v.head.sy, to.head.sy, spec),
    spring(v.head.microX, to.head.eyeMicroX, spec),
    spring(v.head.microY, to.head.eyeMicroY, spec),
    spring(v.head.worry, worry, spec),
  );
  Animated.parallel(moves).start();
}

function lids(v: Values, left: number, right: number, spec: SpringSpec): void {
  Animated.parallel([spring(v.eyes[0].lid, left, spec), spring(v.eyes[1].lid, right, spec)]).start();
}

/** Squeezes the ball for a moment and lets it jump. */
function bounce(v: Values, strength: number, body: SpringSpec, hop: SpringSpec, mat: LogoMaterial): void {
  const mod = MATERIAL_BOUNCE[mat];
  const sqSpec: SpringSpec = [body[0], body[1] * mod.dampScale];
  Animated.parallel([
    spring(v.wide, 1, sqSpec, 2.8 * strength * mod.jiggle),
    spring(v.tall, 1, sqSpec, -2.4 * strength * mod.jiggle),
    spring(v.hop, 0, hop, -90 * strength),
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

function blink(v: Values, timers: Timers, holdMs: number, restLid: number, spec: SpringSpec): void {
  lids(v, SHUT, SHUT, spec);
  timers.after(holdMs, () => lids(v, restLid, restLid, spec));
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
  logo: LogoStyle;
}

export function useMarkMotion({ busy, off, happy, floats, logo }: MarkState): {
  values: Values;
  /** The line is being written, or is just being finished. */
  writing: boolean;
  poke: () => void;
} {
  const still = useReducedMotion();
  const resting = useContext(Resting);
  const kept = useRef<Values | null>(null);
  const v = (kept.current ??= createValues());
  const reaction = useRef(createTimers()).current;
  const reacting = useRef(false);
  const pokes = useRef(0);
  const awake = !still && !off && !resting;
  const [writing, setWriting] = useState(false);

  const tuning = PERSONALITY_TUNING[logo.personality];
  const rest = restFor(logo.personality);

  const suitUp = useCallback(() => {
    reaction.clear();
    reacting.current = true;
    lids(v, tuning.restLid, tuning.restLid, tuning.lid);
    spring(v.smile, 0, FACE).start();
    v.armorShell.setValue(1);
    v.armorFace.setValue(1);
    look(v, SMILE, tuning.look);
    spring(v.turn, 1, tuning.spin).start(({ finished }) => {
      if (finished) v.turn.setValue(0);
    });
    reaction.after(260, () => {
      spring(v.armorShell, 0, ARMOR).start();
    });
    reaction.after(580, () => {
      spring(v.armorFace, 0, ARMOR, -5).start();
      bounce(v, 0.85, tuning.body, tuning.hop, logo.material);
      look(v, rest, tuning.look);
    });
    reaction.after(1150, () => {
      reacting.current = false;
    });
  }, [v, reaction, tuning, rest, logo.material]);

  const react = useCallback(
    (kind: Reaction) => {
      reaction.clear();
      reacting.current = true;
      spring(v.armorShell, 0, ARMOR).start();
      spring(v.armorFace, 0, ARMOR).start();
      lids(v, tuning.restLid, tuning.restLid, tuning.lid);
      const end = () => {
        reacting.current = false;
        lids(v, tuning.restLid, tuning.restLid, tuning.lid);
        look(v, rest, tuning.look);
      };

      if (logo.personality === "tsundere") {
        if (kind === "orbit") {
          spring(v.smile, 0, FACE).start();
          look(v, TSUN_HMPH, tuning.look);
          lids(v, 0.72, 0.72, tuning.lid);
          bounce(v, 0.65, tuning.body, tuning.hop, logo.material);
          reaction.after(950, end);
        } else if (kind === "wink") {
          spring(v.smile, 0, FACE).start();
          look(v, TSUN_HMPH, tuning.look);
          lids(v, 0.74, 0.74, tuning.lid);
          reaction.after(380, () => {
            look(v, TSUN_PEEK, tuning.look);
            lids(v, 0.96, 0.96, tuning.lid);
          });
          reaction.after(820, () => look(v, TSUN_HMPH, tuning.look));
          reaction.after(1180, end);
        } else {
          // Third tap: melts into a smile + spin, then turns back away!
          look(v, SMILE, tuning.look);
          spring(v.smile, 1, FACE).start();
          bounce(v, 0.95, tuning.body, tuning.hop, logo.material);
          spring(v.turn, 1, tuning.spin).start(({ finished }) => {
            if (finished) v.turn.setValue(0);
          });
          reaction.after(850, () => {
            spring(v.smile, 0, FACE).start();
            look(v, TSUN_HMPH, tuning.look);
          });
          reaction.after(1320, end);
        }
        return;
      }

      if (logo.personality === "quiet") {
        spring(v.smile, kind === "orbit" ? 1 : 0, FACE).start();
        if (kind === "orbit") {
          look(v, SMILE, tuning.look);
          bounce(v, 0.42, tuning.body, tuning.hop, logo.material);
          reaction.after(1100, () => spring(v.smile, 0, FACE).start());
          reaction.after(1400, end);
        } else if (kind === "wink") {
          look(v, WINK, tuning.look);
          lids(v, 0.92, SHUT, tuning.lid);
          reaction.after(420, () => lids(v, tuning.restLid, tuning.restLid, tuning.lid));
          reaction.after(820, end);
        } else {
          look(v, QUIET_TILT, tuning.look);
          reaction.after(450, () => blink(v, reaction, tuning.blinkHold, tuning.restLid, tuning.lid));
          reaction.after(1050, end);
        }
        return;
      }

      const boost = logo.personality === "lively" ? 1.28 : 1;
      spring(v.smile, kind === "orbit" ? 1 : 0, FACE).start();
      switch (kind) {
        case "orbit":
          look(v, SMILE, tuning.look);
          bounce(v, 1 * boost, tuning.body, tuning.hop, logo.material);
          spring(v.turn, 1, tuning.spin).start(({ finished }) => {
            if (finished) v.turn.setValue(0);
          });
          reaction.after(920, () => spring(v.smile, 0, FACE).start());
          reaction.after(1150, end);
          break;
        case "wink":
          look(v, WINK, tuning.look);
          bounce(v, 0.8 * boost, tuning.body, tuning.hop, logo.material);
          lids(v, 1, SHUT, tuning.lid);
          reaction.after(340, () => lids(v, tuning.restLid, tuning.restLid, tuning.lid));
          reaction.after(560, end);
          break;
        case "curious":
          look(v, CURIOUS[0], tuning.look);
          bounce(v, 0.4 * boost, tuning.body, tuning.hop, logo.material);
          reaction.after(420, () => look(v, CURIOUS[1], tuning.look));
          reaction.after(550, () => blink(v, reaction, tuning.blinkHold, tuning.restLid, tuning.lid));
          reaction.after(920, end);
          break;
      }
    },
    [v, reaction, tuning, rest, logo.personality, logo.material],
  );

  const poke = useCallback(() => {
    if (!awake || busy) return;
    const count = pokes.current++;
    if (logo.material === "mecha" && (logo.personality === "classic" || count % 3 === 0)) {
      suitUp();
      return;
    }
    react(REACTIONS[count % REACTIONS.length] ?? "orbit");
  }, [awake, busy, logo.material, logo.personality, suitUp, react]);

  useEffect(() => {
    if (!awake || !busy) return;
    setWriting(true);
    v.write.setValue(0);
    const round = Animated.loop(
      Animated.timing(v.write, { toValue: 1, duration: tuning.writeMs, easing: Easing.linear, useNativeDriver: true }),
    );
    round.start();
    return () => {
      round.stop();
      v.write.stopAnimation((at) =>
        Animated.timing(v.write, {
          toValue: 1,
          duration: 520 * (1 - at),
          easing: Easing.linear,
          useNativeDriver: true,
        }).start(({ finished }) => {
          if (finished) setWriting(false);
        }),
      );
    };
  }, [awake, busy, tuning.writeMs, v]);

  useEffect(() => {
    if (!awake || !floats) return;
    const floating = wave(v.float, tuning.floatAmp, tuning.floatMs);
    floating.start();
    return () => {
      floating.stop();
      spring(v.float, 0, tuning.look).start();
    };
  }, [awake, floats, tuning.floatAmp, tuning.floatMs, tuning.look, v]);

  useEffect(() => {
    look(v, rest, tuning.look);
    lids(v, tuning.restLid, tuning.restLid, tuning.lid);
    if (!awake) return;
    const timers = createTimers();
    const blinkNow = () => {
      if (!reacting.current) {
        blink(v, timers, tuning.blinkHold, tuning.restLid, tuning.lid);
        if (Math.random() < tuning.doubleChance) {
          timers.after(tuning.blinkHold * 2, () => blink(v, timers, tuning.blinkHold, tuning.restLid, tuning.lid));
        }
      }
      timers.after(tuning.blinkBase + Math.random() * tuning.blinkSpan, blinkNow);
    };
    timers.after(tuning.blinkBase * 0.9 + Math.random() * 2000, blinkNow);

    const places = watching(logo);
    let place = 0;
    const watch = () => {
      look(v, places[place++ % places.length] ?? rest, tuning.look);
      timers.after(tuning.writeMs / places.length, watch);
    };
    const pool = glancesFor(logo.personality);
    const glance = () => {
      if (!reacting.current) look(v, pool[Math.floor(Math.random() * pool.length)] ?? rest, tuning.look);
      timers.after(tuning.glanceHold + Math.random() * 900, () => {
        if (!reacting.current) look(v, rest, tuning.look);
      });
      timers.after(tuning.glanceBase + Math.random() * tuning.glanceSpan, glance);
    };
    if (busy) watch();
    else timers.after(3000 + Math.random() * 2500, glance);
    return () => {
      timers.clear();
      reaction.clear();
      reacting.current = false;
      v.armorShell.setValue(0);
      v.armorFace.setValue(0);
      lids(v, tuning.restLid, tuning.restLid, tuning.lid);
      spring(v.smile, 0, FACE).start();
      look(v, rest, tuning.look);
    };
  }, [awake, busy, logo, tuning, rest, v, reaction]);

  useEffect(() => {
    if (!happy || off || resting) return;
    if (!still) {
      if (logo.material === "mecha") suitUp();
      else react("orbit");
      return;
    }
    v.smile.setValue(1);
    return () => v.smile.setValue(0);
  }, [happy, off, resting, still, logo.material, suitUp, react, v]);

  return { values: v, writing, poke };
}
