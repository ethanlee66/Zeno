import type { Messages } from "../zh-CN";

const plugins = {
  drop: {
    title: "Drop the plugin package (.zip) here",
    hint: "No need to unzip it",
    pick: "Choose file",
    release: "Release to check this package",
    inspecting: "Checking the package…",
    folder: "That's a folder. Drop the zip file itself, without unzipping it.",
    notZip: "That's not a zip file. Drop the zip file itself, without unzipping it.",
    multiple: "Drop one plugin package at a time.",
    tooBig: "The file is too large. A plugin package can be up to 64 MB.",
    fileChanged: "The file was moved or changed and can't be read any more. Drop it again.",
    unreachable: "Can't reach Zeno. Try again in a moment.",
    failed: "Couldn't check the package",
  },
  install: {
    name: "Name",
    version: "Version",
    size: "Size",
    copySha: "Copy SHA-256",
    trust: "It will run on this computer with your user permissions. Only install plugins from people you trust.",
    install: "Install",
    upgrade: "Upgrade",
    installing: "Installing…",
    failed: "Installation failed",
    copied: "Copied",
  },
} satisfies Messages["plugins"];

export default plugins;
