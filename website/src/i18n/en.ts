import type { SiteCopy } from "./types";

export const EN_COPY: SiteCopy = {
  nav: {
    workflow: "Workbench",
    deliverables: "Deliverables",
    ecosystem: "Ecosystem",
    security: "Control",
    quickstart: "Get Started",
    faq: "FAQ",
    download: "Download",
    themeLabel: "Toggle color theme",
    langLabel: "切换至简体中文",
  },
  hero: {
    titleLine1: "Messages land as local Todos.",
    titleLine2: "Open any one to finish the work.",
    subtitle: "Feishu, WeCom, DingTalk, Slack, email and Git stay on your machine. Zeno reads the context, edits the code and drafts the reply. You approve.",
    ctaMac: "Download for Mac",
    ctaWin: "Windows / CLI",
  },
  funnel: {
    heading: "Turn hundreds of noisy updates into a short list of real tasks.",
    countBefore: "new messages",
    countAfter: "todos",
    steps: [
      "Read-only collectors save messages and attachments from every channel to ~/ZenoData.",
      "Local rules drop routine notices on your machine, so they never reach your todos.",
      "What remains is labelled with its source, domain and priority, ready to open.",
    ],
    signals: [
      { source: "github", text: "Nightly CI build green", muted: true },
      { source: "feishu", text: "Zhou Yuan: flaky login test" },
      { source: "mail", text: "Monthly cloud receipt", muted: true },
      { source: "wecom", text: "Pilot client: pricing tiers" },
      { source: "dingtalk", text: "Office fire drill notice", muted: true },
      { source: "feishu", text: "Lin Xiao: Q3 roadmap review" },
      { source: "github", text: "Dependabot weekly scan", muted: true },
      { source: "mail", text: "Dental checkup tomorrow" },
      { source: "gitlab", text: "Release image published", muted: true },
      { source: "cnb", text: "Auto-merge bot digest", muted: true },
    ],
    decisions: [
      {
        source: "feishu",
        sender: "Zhou Yuan · Platform Team",
        domain: "Work",
        domainTone: "work",
        priority: "P1",
        age: "5m ago",
        summary: "Fix flaky auth_session_refresh timeout in CI and reply in thread",
      },
      {
        source: "wecom",
        sender: "Pebble Pilot Group",
        domain: "Side",
        domainTone: "side",
        priority: "P1",
        age: "18m ago",
        summary: "Check Obsidian pricing notes and answer on-prem seat tiers",
      },
      {
        source: "feishu",
        sender: "Lin Xiao · Roadmap",
        domain: "Work",
        domainTone: "work",
        priority: "P1",
        age: "42m ago",
        summary: "Review Q3 roadmap PDF attachment and confirm milestone dates",
      },
      {
        source: "mail",
        sender: "Riverside Dental",
        domain: "Personal",
        domainTone: "personal",
        priority: "P2",
        age: "1h ago",
        summary: "Confirm tomorrow morning's checkup and reply to the clinic",
      },
    ],
  },
  deliverables: {
    heading: "Every Todo is a domain-bound agent workbench.",
    subheading:
      "Stop context-switching between chat apps, terminals, IDEs, and notes. Read source threads, run code changes, and copy finished replies in one place.",
    cards: [
      {
        tag: "Modeless Coding · Git Worktree",
        title: "Patch code & run tests in an isolated branch",
        description:
          "Reads repositories with zero Git overhead by default. When edits are needed, Zeno creates an isolated Git Worktree mid-turn and runs your test suite without touching your active checkout.",
        source: "feishu",
        sender: "Zhou Yuan",
        channel: "Feishu · Platform Team",
        inbound: "auth_session_refresh timed out twice on staging CI today—clock skew issue?",
        trace: [
          "Read platform-api/tests/auth_session_refresh.rs",
          "zeno_prepare_worktree -> fix/auth-clock-skew",
          "cargo test -p platform-api (4/4 passed · 4s)",
        ],
        artifactLabel: "Branch & thread reply ready",
        artifactMeta: "fix/auth-clock-skew",
        artifactBody:
          "@ZhouYuan Fixed on fix/auth-clock-skew by switching to MockClock::advance(80ms). All 4 local tests pass—ready to open PR.",
        actionPrimary: "Copy & Complete",
        actionSecondary: "Inspect Diff",
      },
      {
        tag: "Workspaces · Obsidian Vaults",
        title: "Cite domain-specific local Obsidian notes",
        description:
          "Bind a local Obsidian vault per domain with incremental full-text search. Zeno looks in the todo's own domain first, and in the others when needed.",
        source: "wecom",
        sender: "Alex Chen",
        channel: "WeCom · Pebble Pilot",
        inbound: "Do you offer tiered seat licensing for air-gapped deployments, and what is the lead time?",
        trace: [
          "Looking in the todo's domain first: [Side]",
          "zeno_search_notes -> on-prem-pricing-2026.md",
          "Drafted grounded response with note citation",
        ],
        artifactLabel: "Grounded in 1 local note",
        artifactMeta: "Obsidian · Side Vault",
        artifactBody:
          "Hi Alex, our air-gapped edition supports 20, 50, or unlimited seat annual tiers, delivered via offline Docker bundle within 3 business days.",
        actionPrimary: "Copy & Complete",
        actionSecondary: "Open Note",
      },
      {
        tag: "Ask Zeno · Parallel Threads",
        title: "Run parallel threads and steer mid-flight",
        description:
          "Launch unlimited concurrent sessions with compact single-line execution traces. Press Enter while busy to queue follow-ups, or Cmd+Enter to interrupt and redirect.",
        source: "antigravity",
        sender: "Ask Zeno Workspace",
        channel: "3 sessions active",
        inbound: "Audit recent commits against MIGRATING.md and export a release summary to Obsidian.",
        trace: [
          "Subtask 1: Diff backend/ & desktop/ commits",
          "Subtask 2: Cross-check docs/MIGRATING.md notes",
          "Prepared vault write proposal -> awaiting approval",
        ],
        artifactLabel: "Note write proposal waiting",
        artifactMeta: "memory/weekly-notes.md",
        artifactBody:
          "Compiled 12 release highlights and migration checks. Approve to write into your Work Obsidian vault with line-by-line diff review.",
        actionPrimary: "Approve Write",
        actionSecondary: "Edit Draft",
      },
    ],
  },
  ecosystem: {
    heading: "Keep your messaging apps and bring your own AI engine.",
    subheading:
      "No team migration required, no locked-in SaaS model markup. Plug in the coding CLIs and API keys you already trust.",
    viewAll: "See full compatibility list",
    dialogTitle: "Supported Sources, AI Engines & Local Protocols",
    closeLabel: "Close dialog",
    groups: [
      {
        title: "Read-Only Signal Collectors",
        items: [
          { id: "feishu", name: "Feishu / Lark" },
          { id: "wecom", name: "WeCom Long-Connection" },
          { id: "dingtalk", name: "DingTalk" },
          { id: "slack", name: "Slack" },
          { id: "mail", name: "IMAP / Exchange EWS Mail" },
          { id: "github", name: "GitHub Issues & PRs" },
          { id: "gitlab", name: "GitLab" },
          { id: "cnb", name: "CNB Git Hosting" },
          { id: "local", name: "Local Git Repos & Apple Calendar", badge: "Calendar macOS only" },
        ],
      },
      {
        title: "Pluggable AI Engines & Session Runners",
        items: [
          { id: "claude", name: "Claude Code (claude)" },
          { id: "antigravity", name: "Antigravity (agy)" },
          { id: "codex", name: "Codex CLI (codex)" },
          { id: "opencode", name: "OpenCode (opencode)" },
          { id: "fast", name: "Fast Brain (DeepSeek / OpenAI / Gemini / Ollama)" },
        ],
      },
      {
        title: "Local Knowledge & Open Protocols",
        note: "Any MCP client supporting stdio or Streamable HTTP can connect to the zeno_* tools, and custom runners plug in via zeno-runner-v1.",
        items: [
          { id: "obsidian", name: "Local Obsidian Vaults (per-domain binding)" },
          { id: "mcp", name: "Local MCP Server (stdio & HTTP :3721/mcp)" },
        ],
      },
    ],
  },
  control: {
    heading: "Nothing goes out until you explicitly say so.",
    subheading:
      "Deterministic guardrails make autonomous execution safe: plain local files, credentials kept out of prompts, and human sign-off on every external write.",
    gateTitle: "Reply Draft · Feishu · Platform Team",
    gateChannel: "Waiting for you",
    gateDone: "Copied and completed",
    gateWaiting: "Collectors are strictly read-only · Agent holds zero outbound send tokens",
    gateDraft:
      "@ZhouYuan Fixed auth_session_refresh timeout on branch fix/auth-clock-skew. All 4 local unit tests are green—opening the PR now and merging to staging this afternoon.",
    gatePrimary: "Copy & Mark Done",
    gateSecondary: "Press E to Edit",
    pillars: [
      {
        title: "Plain Local Markdown Truth",
        body: "Every inbox snapshot, todo (todos/*.md), and memory file lives on disk in ~/ZenoData. Inspect with any editor or export credential-free backups anytime.",
      },
      {
        title: "Everything Filed by Domain",
        body: "Every message, todo, repo, and memory is filed under Work, Side, or Personal. Zeno looks there first and can use the others when the task needs it.",
      },
      {
        title: "OS Keychain & Scoped Sandboxes",
        body: "Secrets stay in macOS Keychain, Windows Credential Manager, or env vars—never leaked into prompt transcripts or committed config files.",
      },
    ],
  },
  quickstart: {
    heading: "Open source under Apache 2.0. Try demo mode in 30 seconds.",
    subheading:
      "Zero monthly seat fees and zero cloud data lock-in. Grab the desktop installer or spin up the fictional demo sandbox locally with one command.",
    badge: "Open Source · Apache 2.0",
    priceMain: "$0",
    priceUnit: "Apache 2.0 · Bring your own AI CLI or Ollama",
    bullets: [
      "Native desktop supervisor for macOS (arm64), Windows (x64), and Linux",
      "Full Todo inline workbench, isolated Git Worktree loop, and Ask Zeno threads",
      "Switch engines mid-session across Claude Code, Antigravity, Codex, OpenCode & Fast Brain",
      "Instant --demo sandbox with fictional todos: no account setup",
    ],
    tabs: [
      {
        id: "mac",
        label: "macOS (Apple Silicon)",
        note: "Drag Zeno.app into Applications. For ad-hoc signed builds, clear quarantine once before first launch:",
        command: "xattr -cr /Applications/Zeno.app && open /Applications/Zeno.app",
      },
      {
        id: "win",
        label: "Windows (x64)",
        note: "Run Zeno-win-x64.exe installer, or launch the standalone CLI + Web demo sandbox in PowerShell:",
        command: ".\\bin\\zeno-server.exe --demo",
      },
      {
        id: "cli",
        label: "CLI Demo / Source",
        note: "Extract the prebuilt archive and open http://127.0.0.1:3721 with fictional demo data:",
        command: "./bin/zeno-server --demo --locale en",
      },
    ],
    copyBtn: "Copy command",
    copiedBtn: "Copied",
    releasesCta: "Download Installers on GitHub Releases",
  },
  faq: {
    heading: "Questions",
    items: [
      {
        q: "Will Zeno ever send messages on Feishu, WeCom, or Email on its own?",
        a: "No. Every collector is strictly read-only. Zeno prepares reply drafts inside the Todo card and stages code edits in isolated branches—sending messages, pushing Git branches, or mutating existing Obsidian notes always waits for your explicit action.",
      },
      {
        q: "Is there a subscription fee on top of my AI plan?",
        a: "No. Zeno is free and open source under Apache 2.0. It runs directly on the AI CLI subscriptions you already use (Claude Code, Antigravity, Codex, OpenCode), your own API keys via Fast Brain, or 100% free local models through Ollama.",
      },
      {
        q: "Where is my data stored?",
        a: "Everything lives locally on your machine inside ~/ZenoData as plain Markdown and JSON files. Context is only sent directly to your chosen AI engine when you triage or run a task session.",
      },
      {
        q: "Will coding inside a Todo mess up my active Git checkout?",
        a: "Never. Repositories are read-only by default. When code modifications are required, Zeno invokes zeno_prepare_worktree to spin up an isolated Git Worktree branch so your working tree and uncommitted edits stay untouched.",
      },
      {
        q: "How does Zeno tell Work and Personal apart?",
        a: "Every message, todo, repo, and memory is filed under one domain. Agents look there first and may use the others when the task needs it. They are told to keep unrelated customers and companies out of anything written for others, and nothing is sent without you.",
      },
      {
        q: "Can I try Zeno before connecting real accounts?",
        a: "Yes. Run zeno-server --demo to launch an isolated temporary sandbox preloaded with sample domains and todos—all collectors and background AI triage remain paused.",
      },
    ],
  },
  footer: {
    closingTitle: "Open your local agent workbench.",
    closingCta: "Get Zeno",
    colProduct: "Product",
    colArchitecture: "Docs & Security",
    linksProduct: [
      { label: "Interactive Demo", href: "#demo" },
      { label: "Signal Filter", href: "#funnel" },
      { label: "Workbench Deliverables", href: "#deliverables" },
      { label: "Apps & AI Engines", href: "#ecosystem" },
      { label: "Quickstart", href: "#quickstart" },
    ],
    linksArch: [
      { label: "Human-in-the-Loop Control", href: "#security" },
      { label: "FAQ", href: "#faq" },
      { label: "Documentation (docs/)", href: "#quickstart", repoKey: "docsUrl" },
      { label: "Security Model (SECURITY.md)", href: "#security", repoKey: "securityUrl" },
      { label: "Apache 2.0 License", href: "#quickstart", repoKey: "licenseUrl" },
    ],
    copyright: "© 2026 Zeno Contributors. Local-first · Human-in-the-loop.",
    license: "Released under the Apache License 2.0",
  },
};
