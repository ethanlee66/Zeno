import { CLASSIC } from "../logic/gaze.ts";
import type { Look } from "./logoEyes.ts";
import type { LogoStyle } from "./logoStyle.ts";

/** Stands in for the console's file of this name: `botDrawing.ts` asks it how the standard logo looks at rest. */
export const restingPose = (_style: LogoStyle): Look => CLASSIC;
