import { mount } from "svelte";
import "./app.css";
import App from "./App.svelte";

function applyStoredThemeForAuxiliaryWindow() {
  try {
    const preset =
      localStorage.getItem("markia.themePreset") ||
      localStorage.getItem("opennote.themePreset") ||
      "github";
    const mode =
      localStorage.getItem("markia.theme") ||
      localStorage.getItem("opennote.theme") ||
      "system";
    const prefersDark = window.matchMedia?.("(prefers-color-scheme: dark)").matches;
    const scheme =
      preset === "night"
        ? "dark"
        : mode === "system"
          ? prefersDark
            ? "dark"
            : "light"
          : mode;
    document.documentElement.setAttribute("data-theme-preset", preset);
    document.documentElement.setAttribute("data-scheme", scheme);
  } catch {
    // Ignore storage access errors
  }
}

const target = document.getElementById("app")!;
const params = new URLSearchParams(window.location.search);

if (params.get("window") === "quick-capture") {
  applyStoredThemeForAuxiliaryWindow();
  void import("./lib/components/QuickCaptureHud.svelte").then(({ default: QuickCaptureHud }) => {
    mount(QuickCaptureHud, { target });
  });
} else {
  mount(App, { target });
}
