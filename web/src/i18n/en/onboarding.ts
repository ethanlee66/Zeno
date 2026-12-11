import type { Messages } from "../zh-CN";

const onboarding = {
  welcome: {
    aria: "Welcome to Zeno",
    title: "Welcome to Zeno",
    subtitle: "Your personal AI chief of staff: watches your messages, keeps your to-dos, writes your brief.",
    language: "Language",
    pitch: [
      { title: "Collect", body: "Read-only pulls of new messages from WeChat, Feishu, mail, code hosts and more." },
      { title: "Triage", body: "Filters the noise and sorts what matters into per-domain to-dos and a daily brief." },
      { title: "You approve", body: "Every external action (sending, merging, changing config) waits for your explicit OK." },
    ],
    engines: "Detected AI engines",
    enginesLoading: "Detecting local AI CLIs…",
    enginesFailed: "Couldn't detect AI engines — check Settings → AI engine later",
    enginesNone: "No AI CLI detected. Collection and to-dos still work; install one and pick it in Settings → AI engine to enable auto-triage.",
    installed: "Installed",
    notDetected: "Not detected",
    setup: "Set up my domains",
    setupHint: "Start from the example template, make it your own domains and sources, then save.",
    demo: "Explore the demo first",
    demoHint: "The demo is a separate server with its own data folder — your config stays untouched. Run in a terminal:",
    copy: "Copy command",
    copied: "Copied",
    dismiss: "Don't show again",
    close: "Close",
  },
  demo: {
    banner: "Demo data — nothing here is real; AI auto-triage is paused",
    howTo: "How do I start for real?",
    howToBody: "Stop the demo server and run the command without --demo to start on your own data folder:",
  },
  empty: {
    title: "Nothing here yet",
    body: "Zeno turns collected messages into to-dos. To get started, you can:",
    quickAdd: "Add a to-do by hand",
    dropFile: "Drop a chat export into",
    dropFileSuffix: " to import it on the next sync",
    configure: "Set up domains & sources",
    briefTitle: "No brief yet",
    briefBody: "Once sources are set up, Zeno triages in the background and writes a daily brief — or you can trigger one now.",
    briefAction: "Go to Settings → Status to generate",
  },
} satisfies Messages["onboarding"];

export default onboarding;
