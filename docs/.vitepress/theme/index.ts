import DefaultTheme from "vitepress/theme";
import { h } from "vue";
import LangSwitch from "./LangSwitch.vue";
import "./mono.css";

export default {
  extends: DefaultTheme,
  Layout: () =>
    h(DefaultTheme.Layout, null, {
      // The same segmented EN / 日本語 control as the landing page, in the
      // nav bar on desktop and in the mobile nav screen. VitePress's default
      // language flyouts are hidden by mono.css.
      "nav-bar-content-after": () => h(LangSwitch),
      "nav-screen-content-after": () => h(LangSwitch, { screen: true }),
    }),
};
