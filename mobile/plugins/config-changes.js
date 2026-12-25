const { AndroidConfig, withAndroidManifest } = require("expo/config-plugins");

/**
 * Folding the phone can change the screen density. Without this Android would then recreate the activity, which drops
 * what is open and the answer of a fingerprint prompt in progress.
 */
module.exports = (config) => withAndroidManifest(config, (c) => {
  const activity = AndroidConfig.Manifest.getMainActivityOrThrow(c.modResults).$;
  const kept = (activity["android:configChanges"] ?? "").split("|").filter(Boolean);
  activity["android:configChanges"] = [...new Set([...kept, "density", "fontScale"])].join("|");
  return c;
});
