// The theme of the screens, and the window of the program that they stand in. In a browser there
// is no such window, and what `tell` says goes nowhere.
import { icon } from "./icons.js";
import { downloaded, way } from "./saving.js";
import { $, actions, app, button, el, say, send } from "./ui.js";

const host = window.ipc;
export const inWindow = Boolean(host);
export const tell = (text) => host?.postMessage(text);

const root = document.documentElement;
const isDark = () => root.dataset.theme === "dark";

function drawSwitch(node) {
  const other = isDark() ? "Tema luminoasă" : "Tema întunecată";
  node.replaceChildren(icon(isDark() ? "sun" : "moon"));
  node.title = other;
  node.setAttribute("aria-label", other);
}

/** Changes the colours of everything at once; `keep` remembers it for the next start. */
export function setTheme(dark, keep = true) {
  root.dataset.theme = dark ? "dark" : "light";
  if (keep) localStorage.setItem("libreconta.theme", root.dataset.theme);
  tell(root.dataset.theme);
  document.querySelectorAll(".theme").forEach(drawSwitch);
}

/** One more switch, for a window that covers the one in the header. */
export function themeSwitch() {
  const node = el("button", { type: "button", class: "theme", onclick: () => setTheme(!isDark()) });
  drawSwitch(node);
  return node;
}
$("theme").addEventListener("click", () => setTheme(!isDark()));
// An open question blocks the page behind it, and a click there goes to the question. The
// switch is still in sight, so it still works. The login covers it, and has its own.
function behind(event) {
  if (event.target.localName !== "dialog" || event.target.matches(".gate")) return false;
  const { left, right, top, bottom } = $("theme").getBoundingClientRect();
  return event.clientX >= left && event.clientX <= right && event.clientY >= top && event.clientY <= bottom;
}
document.addEventListener("click", (event) => { if (behind(event)) setTheme(!isDark()); });
document.addEventListener("pointermove", (event) => $("theme").classList.toggle("pointed", behind(event)));
// Another page of the program was switched, or Windows changed while nothing was chosen here.
addEventListener("storage", (event) => {
  if (event.key === "libreconta.theme" && event.newValue) setTheme(event.newValue === "dark", false);
});
matchMedia("(prefers-color-scheme: dark)").addEventListener("change", (event) => {
  if (!localStorage.getItem("libreconta.theme")) setTheme(event.matches, false);
});
setTheme(isDark(), false);

/** The logo in the colours of the theme. */
export const logo = () => el("div", { class: "logo-of-program", role: "img", "aria-label": "LibreConta, software de contabilitate" });

if (inWindow) {
  root.classList.add("in-window");
  // The menu of the browser has nothing for the screens, only for what is typed or selected.
  addEventListener("contextmenu", (event) => {
    const typed = event.target.closest?.("textarea, input:not([type=checkbox], [type=radio], [type=button])");
    if (!typed && !String(getSelection())) event.preventDefault();
  });
  // A file that is dropped beside its place would take the place of the program.
  for (const name of ["dragover", "drop"]) addEventListener(name, (event) => event.preventDefault());

  // The cross of the window does what "Ieșire" of the menu does.
  addEventListener("leaving", () => {
    if (!app.user || document.querySelector("dialog.gate[open]")) return tell("close");
    tell("busy");
    if (document.querySelector("dialog[open]")) return say("Încheiați întâi ce este deschis, apoi închideți programul", true);
    actions.leaveProgram().catch((error) => say(error.message, true));
  });

  way.keep = async (blob, name) => {
    const response = await send(`/api/window/file?name=${encodeURIComponent(name)}`, { method: "POST", headers: { "Content-Type": "application/octet-stream" }, body: blob });
    // This window only shows a program that was started for the browser.
    if (response.status === 404) return downloaded(blob, name);
    const saved = await response.json().catch(() => null);
    if (!response.ok) return say(saved?.error ?? "Fișierul nu a fost salvat", true);
    const act = (label, what) => button(label, () => tell(`${what}:${saved.number}`));
    say(`Salvat în Descărcări: ${saved.name}`, false, act("Deschide", "open"), act("Arată în dosar", "folder"));
  };
}
