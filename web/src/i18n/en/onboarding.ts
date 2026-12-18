import type { Messages } from "../zh-CN";

const onboarding = {
  welcome: {
    aria: "Welcome to Zeno",
    title: "Welcome to Zeno",
    subtitle: "Your personal agent: watches your messages and keeps your to-dos.",
    language: "Language",
    pitch: [
      { title: "Collect", body: "Read-only pulls of new messages from WeChat, Feishu, mail, code hosts and more." },
      { title: "Triage", body: "Filters the noise and sorts what matters into per-domain to-dos." },
      { title: "You approve", body: "Every external action (sending, merging, changing config) waits for your explicit OK." },
    ],
    engines: "Detected AI engines",
    enginesLoading: "Detecting local AI CLIs…",
    enginesFailed: "Couldn't detect AI engines — check Settings → AI engine later",
    enginesNone: "No local AI CLI detected. You can still get started with zero CLIs by adding an API key or Ollama under Settings → AI engine → Fast Brain.",
    installed: "Installed",
    notDetected: "Not detected",
    setup: "1. Set up domains & sources",
    setupHint: "Recommended order: Domains & sources → AI engine (local CLI or Fast Brain API key) → optional Task session runner.",
    setupBrain: "2. Set up AI engine (CLI / API key)",
    setupRunner: "3. Set up task session runner (optional)",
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
  },
} satisfies Messages["onboarding"];

export default onboarding;
