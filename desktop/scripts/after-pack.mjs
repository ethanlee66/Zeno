import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

/**
 * electron-builder afterPack hook.
 * On unsigned macOS builds (no Developer ID certificate), ad-hoc re-sign the whole .app bundle
 * after extraResources (bin/*, web/dist/*) are copied in, so Apple Silicon Gatekeeper / AMFI sees
 * a consistent bundle seal inside the resulting .dmg.
 */
export default async function afterPack(context) {
  if (context.electronPlatformName !== "darwin") return;
  const hasRealCert = Boolean(process.env.CSC_LINK || process.env.CSC_NAME)
    && process.env.CSC_IDENTITY_AUTO_DISCOVERY !== "false";
  if (hasRealCert) return;

  const appName = `${context.packager.appInfo.productFilename}.app`;
  const appPath = path.join(context.appOutDir, appName);
  if (!fs.existsSync(appPath)) return;

  console.log(`[afterPack] Ad-hoc signing ${appPath}`);
  execFileSync("codesign", ["--force", "--deep", "-s", "-", appPath], { stdio: "inherit" });
}
