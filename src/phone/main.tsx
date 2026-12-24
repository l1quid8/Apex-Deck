import { createRoot } from "react-dom/client";
import { Capacitor, registerPlugin } from "@capacitor/core";
import { Keyboard } from "@capacitor/keyboard";

import "../styles.css";
import "../glass-theme.css";
import "../clay-theme.css";
import "../appearance-settings.css";
import "../bot-chip-styles.css";
import "../thinkingGlyph.css";
import { PhoneApp } from "./PhoneApp";
import { keyboardLayoutMode } from "./androidNavigation";
import { watchPhoneTransparency, type PhoneTransparency } from "./appearance";
// Phone overrides follow the shared components' styles in both dev and bundled builds.
import "./phone.css";
import "./composer-panel.css";
import "./work-location.css";
import "./phone-themes.css";

const root = document.documentElement;
const view = window.visualViewport;
const layoutMode = Capacitor.isPluginAvailable("Keyboard")
  ? keyboardLayoutMode(Capacitor.getPlatform())
  : "viewport";

if (Capacitor.isPluginAvailable("ApexAppearance")) {
  watchPhoneTransparency(registerPlugin<PhoneTransparency>("ApexAppearance"), reduced => root.toggleAttribute("data-phone-solid", reduced));
}

if (layoutMode === "ios-manual") {
  // In the iPhone app the web view is the screen's root view, so iOS resets
  // any size the Keyboard plugin gives it ("native" resize never stuck, and
  // the keyboard covered the composer). capacitor.config.json sets resize
  // "none" and the app shortens itself by the height the plugin reports,
  // which also tells the tabs when to step aside. No Previous/Next/Done bar
  // over the keyboard, as in Messages.
  // The plugin only reports on show and hide. Turning the phone with the keyboard up changes the
  // screen height without either, so a resize fits again with the last height it reported.
  let lastKeyboard = 0;
  const fit = (keyboard: number) => {
    lastKeyboard = keyboard;
    if (keyboard > 0) root.style.setProperty("--ph-height", `${window.innerHeight - keyboard}px`);
    else root.style.removeProperty("--ph-height");
    root.toggleAttribute("data-keyboard", keyboard > 0);
    if (window.scrollY !== 0) window.scrollTo(0, 0);
  };
  void Keyboard.setAccessoryBarVisible({ isVisible: false });
  void Keyboard.addListener("keyboardWillShow", (info) => fit(info.keyboardHeight));
  void Keyboard.addListener("keyboardDidShow", (info) => fit(info.keyboardHeight));
  void Keyboard.addListener("keyboardWillHide", () => fit(0));
  window.addEventListener("resize", () => { if (lastKeyboard > 0) fit(lastKeyboard); });
  // WKWebView may still nudge the page up to reveal the focused box.
  window.addEventListener("scroll", () => {
    if (window.scrollY !== 0) window.scrollTo(0, 0);
  });
} else if (layoutMode === "android-resize") {
  // On Android, the OS/WebView resizes the layout viewport when the keyboard
  // opens, so subtracting keyboardHeight from window.innerHeight double-shrinks
  // the screen. Keyboard.setAccessoryBarVisible is also unimplemented on Android.
  let keyboardVisible = false;
  const syncViewport = (visible = keyboardVisible) => {
    keyboardVisible = visible;
    const viewportHeight = view ? view.height : window.innerHeight;
    const shrunkByKeyboard = window.innerHeight - viewportHeight > 120;
    const open = visible || shrunkByKeyboard;
    if (shrunkByKeyboard && view) root.style.setProperty("--ph-height", `${view.height}px`);
    else root.style.removeProperty("--ph-height");
    root.toggleAttribute("data-keyboard", open);
    if (window.scrollY !== 0) window.scrollTo(0, 0);
  };
  const onResize = () => syncViewport();
  const onScroll = () => {
    if (window.scrollY !== 0) window.scrollTo(0, 0);
  };
  const listeners = [
    Keyboard.addListener("keyboardWillShow", () => syncViewport(true)),
    Keyboard.addListener("keyboardDidShow", () => syncViewport(true)),
    Keyboard.addListener("keyboardWillHide", () => syncViewport(false)),
    Keyboard.addListener("keyboardDidHide", () => syncViewport(false)),
  ];
  window.addEventListener("resize", onResize);
  window.addEventListener("scroll", onScroll);
  view?.addEventListener("resize", onResize);
  view?.addEventListener("scroll", onScroll);
  window.addEventListener("pagehide", () => {
    for (const pending of listeners) void pending.then((handle) => handle.remove()).catch(() => {});
    window.removeEventListener("resize", onResize);
    window.removeEventListener("scroll", onScroll);
    view?.removeEventListener("resize", onResize);
    view?.removeEventListener("scroll", onScroll);
  }, { once: true });
  syncViewport(false);
} else if (view) {
  // In Safari the keyboard is laid over the page instead of shrinking it.
  // Keep the app the height that's still visible, so the composer sits on
  // top of the keyboard.
  const fit = () => {
    root.style.setProperty("--ph-height", `${view.height}px`);
    root.toggleAttribute("data-keyboard", window.innerHeight - view.height > 120);
    if (window.scrollY !== 0) window.scrollTo(0, 0);
  };
  view.addEventListener("resize", fit);
  view.addEventListener("scroll", fit);
  fit();
}

createRoot(document.getElementById("root")!).render(<PhoneApp />);
