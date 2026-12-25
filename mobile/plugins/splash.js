const {
  AndroidConfig: { Colors, Styles },
  withAndroidColors,
  withAndroidColorsNight,
  withAndroidStyles,
} = require("expo/config-plugins");

const COLOR = "splashscreen_background";
const THEME = { name: "Theme.App.SplashScreen", parent: "AppTheme" };

/** The start screen: the app icon on the app's own background (`shell` in `src/logic/tokens.ts`), light and dark. */
module.exports = (config, { light, dark }) => {
  const paint = (value) => (c) => {
    c.modResults = Colors.assignColorValue(c.modResults, { name: COLOR, value });
    return c;
  };
  config = withAndroidColors(config, paint(light));
  config = withAndroidColorsNight(config, paint(dark));
  return withAndroidStyles(config, (c) => {
    for (const name of ["android:windowBackground", "android:windowSplashScreenBackground"]) {
      c.modResults = Styles.assignStylesValue(c.modResults, {
        add: true,
        parent: THEME,
        name,
        value: `@color/${COLOR}`,
      });
    }
    return c;
  });
};
