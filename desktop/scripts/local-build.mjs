import fs from "node:fs";
import path from "node:path";

/** Marks an app that was built on this computer: the updater never replaces it with a downloaded release
 *  (`isLocalBuild` in src/main/updaterRules.ts). */
const LOCAL_BUILD_ARG = "-c.extraMetadata.zenoLocalBuild=true";

/** What electron-builder is called with for the app that install-macos.mjs installs. */
export function localBuilderArgs(adhoc) {
  // A secure timestamp only matters for distribution, and costs a request to Apple per signed file.
  return ["--mac", "dir", adhoc ? "-c.mac.identity=null" : "-c.mac.timestamp=none", LOCAL_BUILD_ARG];
}

/** Throws unless the mark is in the package.json inside the built app (asar stores files as they are). */
export function assertLocalBuild(appPath) {
  const asar = fs.readFileSync(path.join(appPath, "Contents", "Resources", "app.asar"));
  if (!/"zenoLocalBuild":\s*true\b/.test(asar.toString("latin1"))) {
    throw new Error(`${appPath} is not marked as a local build; an update could replace it with a downloaded release.`);
  }
}
