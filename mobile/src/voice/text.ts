import { getLocale } from "../i18n";
import type { Hint } from "./dictation.ts";

const zh = {
  start: "语音输入",
  finish: "停止并转写",
  startHint: "点按开始，再点按停止",
  recording: "正在录音",
  letGo: "松开取消",
  reading: "正在转写",
  failed: "没能转写。",
  discard: "丢弃",
  allow: "去允许",
  hint: {
    again: "再按一次开始",
    denied: "需要麦克风权限才能语音输入。",
    noMicrophone: "没能录音，请重试。",
    unheard: "未识别到语音",
    cloud: "本次使用云端转写",
  } satisfies Record<Hint, string>,
};
const en: typeof zh = {
  start: "Dictate",
  finish: "Stop and transcribe",
  startHint: "Tap to start, tap again to stop",
  recording: "Recording",
  letGo: "Let go to cancel",
  reading: "Transcribing",
  failed: "Couldn't transcribe this.",
  discard: "Discard",
  allow: "Allow",
  hint: {
    again: "Press again to start",
    denied: "Dictation needs microphone access.",
    noMicrophone: "Couldn't record. Try again.",
    unheard: "No speech recognized",
    cloud: "Transcribed in the cloud this time",
  },
};

export const words = (): typeof zh => (/^zh\b/i.test(getLocale()) ? zh : en);
