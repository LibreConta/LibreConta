// The desktop and its windows. Each screen opens in a window of its own; the one in front has
// the id `screen`, which is how the rest of the program finds what the user works in.
import { icon } from "./icons.js";
import { newSaying } from "./sayings.js";
import { $, app, el } from "./ui.js";

const KEY = "libreconta.windows";
const read = () => { try { return JSON.parse(localStorage.getItem(KEY) ?? "{}"); } catch { return {}; } };
const keep = (key, place) => localStorage.setItem(KEY, JSON.stringify({ ...read(), [key]: place }));
export const forgetPlaces = () => localStorage.removeItem(KEY);

/** Every open window, the one in front last. */
export const windows = [];
export const front = () => windows.at(-1) ?? null;
/** Set by `ui.js`: how windows start, and what follows their changes. */
export const rules = { remember: true, maximized: false, closing: async () => true, activated: () => {}, freshen: () => {} };

const place = () => $("place");
const around = (value, low, high) => Math.min(Math.max(value, low), Math.max(low, high));

/** Shows a window at its place. It stands whole on the desktop, moved first and then made
 * smaller, except while the user drags it: then it may be pushed partly out. */
function put(win, dragged = false) {
  const area = place().getBoundingClientRect();
  const { style } = win.node;
  win.node.classList.toggle("maximized", win.maximized);
  if (win.maximized) {
    style.left = style.top = "0px";
    style.width = `${area.width}px`;
    style.height = `${area.height}px`;
    return;
  }
  const width = around(win.place.width, 320, area.width);
  const height = around(win.place.height, 200, area.height);
  style.width = `${width}px`;
  style.height = `${height}px`;
  // While dragged, the title stays in reach.
  style.left = `${around(win.place.left, 0, area.width - (dragged ? Math.min(width, 120) : width))}px`;
  style.top = `${around(win.place.top, 0, area.height - (dragged ? 28 : height))}px`;
}

function remember(win) {
  if (rules.remember) keep(win.key, { ...win.place, maximized: win.maximized });
}

/** Moves or resizes with the mouse. */
function drag(handle, win, change) {
  handle.addEventListener("pointerdown", (event) => {
    if (event.button !== 0 || event.target.closest("button") || win.maximized) return;
    event.preventDefault();
    // From where it stands now, which may not be where it was asked to stand.
    const { offsetLeft: left, offsetTop: top, offsetWidth: width, offsetHeight: height } = win.node;
    const start = { x: event.clientX, y: event.clientY, left, top, width, height };
    Object.assign(win.place, { left, top, width, height });
    handle.setPointerCapture(event.pointerId);
    const move = (e) => { change(win.place, start, e.clientX - start.x, e.clientY - start.y); put(win, true); };
    const done = () => {
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", done);
      remember(win);
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", done);
  });
}

// The first size of the windows: three usual ones, and the lists. They were measured with smaller
// letters and rows; `grown` gives the present ones the same room.
const grown = { wide: 1.05, high: 1.1 };
const large = [1006, 662];
const middle = [910, 612];
const small = [792, 536];
// A record with many fields, or a wide table, gets the whole width of the desktop.
const full = (high) => [Infinity, high];
const sizes = { payroll: full(662), assets: full(612), shareholders: full(612), perDiem: full(612), workNorms: full(536), cheques: full(552), itemCard: full(536), stockStatus: full(662),
  salesReport: full(662), orderStatus: full(612), importData: full(612), chequeReport: full(536), suppliers: full(488), customers: full(488), agents: full(396), accounts: [520, 476], warehouses: full(452), items: full(480), itemTypes: full(536), employees: full(662), leaves: full(662), groups: [656, 480], branches: [656, 480],
  cash: middle, bank: middle, advances: middle, cashFx: middle, bankFx: middle, advancesFx: middle, transfers: small, consumption: [810, 572], closing: [848, 606],
  ledger: [536, 522], sheet: [848, 584], supplierStatement: small, customerStatement: small, journal: middle, inventory: small, vat: middle, sgr: middle, management: [660, 532], productionReport: middle,
  deferrals: full(536), filings: full(612), dashboards: middle, vehicles: middle, intrastat: middle, payrollSetup: middle, numbering: small };
function firstPlace(key) {
  const area = place().getBoundingClientRect();
  const kept = rules.remember ? read()[key] : null;
  if (kept) return [kept, Boolean(kept.maximized)];
  const [wide, high] = sizes[key] ?? large;
  // A large screen has room for more of a page.
  const more = area.width > 1700 && area.height > 900 ? 1.12 : 1;
  const width = Math.min(area.width - 8, Math.round(wide * grown.wide * more));
  let height = Math.min(area.height - 8, Math.round(high * grown.high * more));
  // What waits for the user stays in sight at the top right, when the desktop is not a low one.
  const links = $("links").getBoundingClientRect();
  const covers = area.height > 700 && links.width > 0 && (area.width + width) / 2 > links.left - area.left;
  const free = covers ? links.bottom - area.top + 5 : 4;
  if (covers) height = Math.min(height, area.height - free - 4);
  // In the middle of the desktop, and never quite over the title of the one behind.
  const step = windows.some((w) => !w.minimized) ? 12 * (windows.length % 4) : 0;
  return [{ left: Math.max(4, Math.round((area.width - width) / 2) - step), top: Math.max(free, Math.round((area.height - height) / 2) - step), width, height }, rules.maximized];
}

const control = (label, work, sign) => el("button", { type: "button", class: `control ${sign}`, "aria-label": label, title: label, tabindex: "-1", onclick: work });

/** An empty window that is not on the desktop yet. */
export function make(key) {
  const body = el("div", { class: "body" });
  const title = el("span", { class: "title" });
  const picture = el("span", { class: "picture" });
  const win = { key, name: key, body, root: null, latest: null, minimized: false };
  const larger = control("Maximizare", () => maximize(win), "larger");
  const bar = el("div", { class: "titlebar" }, picture, title,
    control("Minimizare", () => minimize(win), "smaller"), larger, control("Închidere fereastră", () => close(win), "closes"));
  bar.addEventListener("click", (e) => { if (!e.target.closest("button")) rules.freshen(); });
  bar.addEventListener("dblclick", (e) => { if (!e.target.closest("button")) maximize(win); });
  const edges = ["right", "bottom", "corner"].map((side) => el("div", { class: `edge ${side}` }));
  win.node = el("section", { class: "window" }, bar, body, ...edges);
  // Before anything else sees the click, the window is the one in front.
  win.node.addEventListener("pointerdown", () => activate(win), true);
  win.node.addEventListener("focusin", () => activate(win));
  drag(bar, win, (now, start, x, y) => { now.left = Math.max(0, start.left + x); now.top = Math.max(0, start.top + y); });
  drag(edges[0], win, (now, start, x) => { now.width = Math.max(320, start.width + x); });
  drag(edges[1], win, (now, start, x, y) => { now.height = Math.max(200, start.height + y); });
  drag(edges[2], win, (now, start, x, y) => { now.width = Math.max(320, start.width + x); now.height = Math.max(200, start.height + y); });
  win.entitle = (text, name) => {
    title.textContent = text;
    win.node.setAttribute("aria-label", text);
    picture.replaceChildren(icon(name) ?? icon("saft"));
  };
  return win;
}

/** Puts the content of a screen into its window, and the window in front when it is new. */
export function fill(win, root) {
  win.body.replaceChildren(root);
  win.root = root;
  if (!win.node.isConnected) {
    [win.place, win.maximized] = firstPlace(win.key);
    win.place = { ...win.place };
    windows.push(win);
    place().append(win.node);
    put(win);
    activate(win);
  } else if (front() === win) activate(win);
}

export function activate(win) {
  if (win.minimized) {
    win.minimized = false;
    win.node.hidden = false;
    drawTray();
  }
  const before = front();
  const changed = before !== win || !win.root?.id;
  if (before !== win) windows.push(...windows.splice(windows.indexOf(win), 1));
  windows.forEach((w, index) => {
    w.node.style.zIndex = String(index + 1);
    w.node.classList.toggle("front", w === win);
    if (w !== win) w.root?.removeAttribute("id");
  });
  if (win.root) win.root.id = "screen";
  if (!changed) return;
  app.screen = win.name;
  rules.activated(win, before !== win);
}

function maximize(win) {
  win.maximized = !win.maximized;
  put(win);
  remember(win);
}

function minimize(win) {
  win.minimized = true;
  win.node.hidden = true;
  windows.unshift(...windows.splice(windows.indexOf(win), 1));
  win.root?.removeAttribute("id");
  drawTray();
  next();
}

/** The windows that were made small, at the bottom of the desktop. */
function drawTray() {
  const small = windows.filter((w) => w.minimized);
  $("tray").replaceChildren(...small.map((w) => el("button", { type: "button", onclick: () => { activate(w); rules.freshen(); } }, w.node.getAttribute("aria-label"))));
}

function next() {
  const shown = windows.findLast((w) => !w.minimized);
  if (shown) {
    activate(shown);
    shown.root?.focus({ preventScroll: true });
  } else {
    app.screen = null;
    newSaying();
  }
}

/** Closes a window, unless the user stays with what is typed in it. */
export async function close(win) {
  if (!(await rules.closing(win))) return false;
  remove(win);
  next();
  rules.freshen();
  return true;
}
function remove(win) {
  const at = windows.indexOf(win);
  if (at >= 0) windows.splice(at, 1);
  win.node.remove();
  win.latest = null;
  drawTray();
}
/** Another company has nothing to do with what is open. */
export function closeAll(except = []) {
  for (const win of [...windows]) if (!except.includes(win.key)) remove(win);
  next();
}

/** Next to each other, or one behind the other, as the menu of windows does it. */
export function arrange(way) {
  const area = place().getBoundingClientRect();
  const open = windows.filter((w) => !w.minimized);
  open.forEach((win, index) => {
    win.maximized = false;
    if (way === "cascade") {
      Object.assign(win.place, { left: 4 + index * 24, top: 4 + index * 24, width: Math.min(area.width - 8 - open.length * 24, 1240), height: Math.min(area.height - 8 - open.length * 24, 780) });
    } else {
      const columns = way === "beside" ? open.length : 1;
      const rows = way === "beside" ? 1 : open.length;
      Object.assign(win.place, { left: (area.width / columns) * (index % columns), top: (area.height / rows) * (columns === 1 ? index : 0), width: area.width / columns, height: area.height / rows });
    }
    put(win);
  });
}

// The desktop changes its size with that of the program, or when the header takes two lines.
new ResizeObserver(() => windows.forEach((win) => put(win))).observe(document.getElementById("place"));
