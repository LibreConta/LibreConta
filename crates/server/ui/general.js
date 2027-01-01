// The general preferences of this browser: the companies as links in the header, their
// order, and the letters of the screens.
import { $, allowed, app, call, choose, el, guarded, hooks, open, say } from "./ui.js";

import { rules } from "./windows.js";

const KEY = "libreconta.general";
const usual = { links: false, sorted: false, size: "", font: "", backup_on_exit: true, quiet: true, remember: true, maximized: false, buttons: false, interval: false, print_window: true, sign_after: true, filing_counter: false, filing_receipts: true };
export function preferences() {
  try {
    return { ...usual, ...JSON.parse(localStorage.getItem(KEY) ?? "{}") };
  } catch {
    return { ...usual };
  }
}

function applyLetters() {
  const { size, font, remember, maximized, buttons } = preferences();
  document.documentElement.classList.toggle("all-buttons", buttons);
  Object.assign(rules, { remember, maximized });
  document.body.style.fontSize = size ? `${Number(size)}px` : "";
  document.body.style.fontFamily = font === "serif" || font === "monospace" ? font : "";
}

export function savePreferences(next) {
  localStorage.setItem(KEY, JSON.stringify(next));
  applyLetters();
  companyLinks();
}
applyLetters();

// It runs after every screen, so it must leave the message of the operation alone.
const report = (error) => say(error.message, true);

/** A link for each company; choosing one keeps the screen and shows its data there. */
export function companyLinks() {
  (async () => {
    const { links, sorted } = preferences();
    if (!links || !app.user) return $("companies")?.remove();
    const firms = (await call("GET", "")).filter((f) => !f.blocked);
    if (sorted) firms.sort((a, b) => a.name.localeCompare(b.name, "ro"));
    // Looked for after the wait: another call may have made the bar meanwhile.
    let bar = $("companies");
    if (!bar) {
      bar = el("nav", { id: "companies", "aria-label": "Societăți" });
      $("place").append(bar);
    }
    bar.replaceChildren(...firms.map((firm) => el("button", {
      type: "button",
      "aria-pressed": String(firm.code === app.firm?.code),
      onclick: guarded(async () => {
        if (firm.code === app.firm?.code) return;
        const screen = app.screen;
        await choose(firm);
        await open(allowed(screen) ? screen : "firms");
      }),
    }, `${firm.code} ${firm.name}`)));
  })().catch(report);
}

let sound = null;
/** A short tone after a save, a lower one after a refusal, when the sounds are on. */
export function beep(error) {
  if (preferences().quiet) return;
  sound ??= new AudioContext();
  const tone = sound.createOscillator();
  const volume = sound.createGain();
  tone.frequency.value = error ? 220 : 880;
  volume.gain.value = 0.05;
  tone.connect(volume).connect(sound.destination);
  tone.start();
  tone.stop(sound.currentTime + (error ? 0.25 : 0.08));
}
hooks.said = beep;
