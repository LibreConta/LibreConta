// Shared state, DOM helpers, the menu and the parts that several screens use.
import { keepFile } from "./saving.js";
import { dateBox, isDated, watch } from "./dates.js";
import { icon } from "./icons.js";
import { activate, close as closeWindow, closeAll, fill, front, make, rules, windows } from "./windows.js";

export const $ = (id) => document.getElementById(id);
export const today = new Date();
export const iso = (d) => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
export const roDate = (text) => text.split("-").reverse().join(".");
/** A moment of the server, which keeps them in UTC, as the clock of this computer says it. */
export const localTime = (at) => new Date(at).toLocaleString("ro-RO");
export const money = (text) => {
  const [whole, cents] = text.split(".");
  return `${whole.replace(/\B(?=(\d{3})+$)/g, "\u00a0")}.${cents}`;
};
export const cents = (text) => Math.round(Number(text) * 100);
/** Reads 1 000.50 as well as 1.000,50. A dot before three digits groups thousands, so 1.000 is one thousand. */
export const typed = (text) => {
  const compact = text.replace(/\s/g, "");
  const grouped = /^-?\d{1,3}(\.\d{3})+(,\d{1,2})?$/.test(compact);
  return (grouped ? compact.replaceAll(".", "") : compact).replace(",", ".") || "0";
};
export const monthNames = ["Ianuarie", "Februarie", "Martie", "Aprilie", "Mai", "Iunie", "Iulie", "August", "Septembrie", "Octombrie", "Noiembrie", "Decembrie"];
export const monthTitle = (month) => `${monthNames[Number(month.slice(5)) - 1]} ${month.slice(0, 4)}`;
export const zeroBlank = (text) => (cents(text) === 0 ? "" : money(text));
/** Drops trailing zeros but keeps at least `keep` decimals: `12.5000` is `12.50` with 2. */
export const short = (text, keep = 0) => text.replace(new RegExp(`(\\.\\d{${keep}}\\d*?)0+$`), "$1").replace(/\.$/, "");
/** "o problemă", "3 probleme", "21 de probleme". */
export const counted = (n, one, many) => (n === 1 ? one : `${n} ${n % 100 > 0 && n % 100 < 20 || n === 0 ? "" : "de "}${many}`);
export const digitsOnly = (e) => { e.target.value = e.target.value.replace(/\D/g, ""); };

/** What the screens keep about the books of one company between two openings: the record that
 * is chosen, the filters that name one and what waits to be typed. A new one that names
 * a record belongs here: another company starts without any of it, as at the first opening. */
const remembered = () => ({
  documents: { in: {}, out: {} }, registers: {}, stock: {}, status: {}, card: {},
  ...Object.fromEntries(["assetDraft", "assetId", "chequeFilter", "contracts", "deferral", "financials", "fx", "imports",
    "filings", "incomeId", "instrumentAccount", "labels", "leaves", "lotFor", "mailTo", "managed", "normFilter", "opening", "openingDocument",
    "orders", "packages", "payrollId", "pos", "purchaseAccount", "regesEmployee", "registerFilter", "reports", "saft", "sheetRow",
    "statement", "transportId", "tripFilter", "vehicleId"].map((name) => [name, null])),
});
export const app = { user: null, options: null, auto: null, firm: null, start: null, closing: null, settings: null, accounts: [], from: "", to: "", openingMonth: iso(today).slice(0, 7), screen: "firms", groupTab: "activities", changes: 0, vatTab: "in", objectTab: "use", ...remembered() };
/** Every screen by its name, filled by app.js. */
export const screens = {};

export function el(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (key.startsWith("on")) node.addEventListener(key.slice(2), value);
    else if (key === "class") node.className = value;
    else if (typeof value === "boolean") node.toggleAttribute(key, value);
    else if (value !== undefined && value !== null) node.setAttribute(key, value);
  }
  node.append(...children.filter((c) => c !== null && c !== undefined));
  return node;
}

let messageTimer;
/** A message at the bottom of the program; `buttons` offer what can be done next. */
export function say(text, error = false, ...buttons) {
  clearTimeout(messageTimer);
  $("message").replaceChildren(el("p", { class: error ? "error" : "" }, text, ...buttons));
  hooks.said?.(error);
  // A note of several lines takes longer to read.
  messageTimer = setTimeout(() => $("message").replaceChildren(), buttons.length ? 15000 : error || text.includes?.("\n") ? 9000 : 3500);
}

/** What the option of a partner or of an article carries: its "Informații suplimentare" and barcode. */
export const optionData = (record) => ({ "data-notes": record?.notes || undefined, "data-barcode": record?.barcode || undefined });

// "Informații suplimentare" of a partner or of an article is said when a list gets it, on every screen
// with such a list.
// The names of those lists; `name` and `supplier` are filters of reports.
const noted = ["partner", "item", "target", "name", "supplier"];
export function sayNotes(select) {
  if (!noted.includes(select.name)) return;
  const text = select.selectedOptions[0]?.dataset.notes;
  if (!text) return $("message").querySelector(".kept")?.remove();
  say(text);
  // What the screen starts on the choice clears the old messages; this one stays its time.
  $("message").firstChild.classList.add("kept");
}
document.addEventListener("change", (event) => { if (event.target.matches("select")) sayNotes(event.target); }, true);

/** Gives the options of a list of names of partners or articles their "Informații suplimentare", from
 * the records at `path`. A user without the right of that list gets none. */
export function noteNames(node, path) {
  book("GET", path).then((rows) => {
    const notes = new Map(rows.filter((r) => r.notes).map((r) => [r.name, r.notes]));
    for (const option of node.querySelectorAll("option")) if (notes.has(option.value)) option.dataset.notes = notes.get(option.value);
  }).catch(() => {});
}

export const refused = new Error("");

// The browser gives the cookie of the session to every port of this computer. This second
// secret stays in the store of this port alone and goes along in a header.
const PROOF = "libreconta-session";
export const keepProof = (proof) => localStorage.setItem(PROOF, proof);
/** The name of this page for the server, which tells the changes of others from its own. */
const STATION = [...crypto.getRandomValues(new Uint8Array(12))].map((byte) => byte.toString(16).padStart(2, "0")).join("");
/** `fetch` with the proof of the session. Every request to the server goes through it. */
export const send = (path, init = {}) => fetch(path, { ...init, headers: { ...init.headers, Station: STATION, "X-Session": localStorage.getItem(PROOF) ?? "" } });

/** Saves what a route answers as a file. A plain link would carry no proof. */
async function fetched(path, init) {
  const response = await send(path, init);
  if (!response.ok) throw new Error((await response.json().catch(() => null))?.error || `Eroare ${response.status}`);
  return [response, /filename="([^"]+)"/.exec(response.headers.get("Content-Disposition") ?? "")?.[1]];
}
/** A file of the server as text, with its name. */
export async function textFile(path) {
  const [response, name] = await fetched(path);
  return { name, xml: await response.text() };
}
export async function saveFile(path, name, init) {
  const [response, given] = await fetched(path, init);
  await keepFile(await response.blob(), name || given || "fisier");
}
/** The address of a picture of the server for an `img`, or nothing. The plain address would
 * not carry the session. */
export async function picture(path) {
  const response = await send(path);
  return response.status === 200 ? URL.createObjectURL(await response.blob()) : null;
}
/** Set by the modules that the shared parts call back into. */
export const hooks = { renew: null, shown: null, fronted: null, said: null, printWindow: null };
/** Menu entries that run something instead of opening a screen. */
export const actions = {};

/**
 * Status 409 carries a question with its key. The same request goes out again with the keys
 * of all the questions that the user agreed to, until nothing more is asked.
 */
export async function agree(data, agreed) {
  const answer = await ask(data.question, data.yes, agreed.length > 0);
  if (!answer) throw refused;
  return answer === "all" ? ["1"] : [...agreed, data.key];
}
/** Windows that are being drawn and have had no answer yet. */
const drawing = new Set();
export async function call(method, path, body, agreed = [], amend) {
  const seen = method === "GET" ? undefined : front()?.data;
  const response = await send(`/api/companies${path}`, {
    method,
    headers: { ...(body === undefined ? {} : { "Content-Type": "application/json" }), ...(agreed.length ? { Confirmed: agreed.join() } : {}), ...(seen ? { Seen: seen } : {}) },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  // The first answer to a window that is being drawn says how old its data are.
  if (method === "GET") for (const win of drawing) { win.data = response.headers.get("Seen"); drawing.delete(win); }
  const text = await response.text();
  let data = null;
  try { data = JSON.parse(text); } catch { data = { error: text }; }
  if (response.status === 401 && data?.login && hooks.renew) {
    await hooks.renew();
    return call(method, path, body, agreed, amend);
  }
  if (response.status === 409 && data?.question) {
    const answers = await agree(data, agreed);
    // `amend` puts a further answer of the user into the body.
    return call(method, path, amend ? await amend(data.question, body) : body, answers, amend);
  }
  // `halts`: whatever comes after it would end the same way.
  if (!response.ok) throw Object.assign(new Error(data?.error || `Eroare ${response.status}`), { halts: data?.halts });
  if (method !== "GET") app.changes += 1;
  return data;
}
export const book = (method, path, body, amend) => call(method, `/${app.firm.code}${path}`, body, [], amend);
export const query = (values) => `?${new URLSearchParams(values)}`;

/** What the user reads. The browser speaks English when nobody answers a request. */
export const worded = (error) => (error instanceof TypeError && /fetch|network/i.test(error.message) ? "Programul nu răspunde. Dacă s-a oprit, porniți-l din nou." : error.message);
export function guarded(work) {
  return async (event) => {
    // A key goes into its field unless the work itself stops it.
    if (event?.type !== "keydown") event?.preventDefault?.();
    if (!$("message").querySelector(".kept")) $("message").replaceChildren();
    try { await work(event); } catch (error) { if (error !== refused && !error.shown) say(worded(error), true); }
  };
}

const underlined = (text) => {
  const at = text.indexOf("_");
  return at < 0 ? [text] : [text.slice(0, at), el("u", {}, text[at + 1]), text.slice(at + 2)];
};
/** A button whose underlined letter works with Alt, as in the menu of a desktop program. */
export function button(text, work, props = {}) {
  const at = text.indexOf("_");
  const children = at < 0 ? [text] : [el("span", {}, ...underlined(text))];
  // The key of "Ș" is S: the letters are typed without their marks.
  const extra = at < 0 ? {} : { "data-key": text[at + 1].normalize("NFD")[0].toLowerCase() };
  const node = el("button", { type: "button", ...extra, ...props }, ...children);
  // The main button of a form saves it, so from here on there is nothing left to lose.
  let busy = false;
  node.run = guarded(async (event) => {
    // A second click while the first still waits would save twice.
    if (busy) return;
    busy = true;
    const form = node.classList.contains("main") ? node.closest(".form") : null;
    const dirty = form?.dataset.dirty;
    if (form) delete form.dataset.dirty;
    try {
      // A save button may stand in a bar under its form, as in a window of its own.
      const beside = node.parentElement?.previousElementSibling;
      if (node.matches(".main, .saves")) askFilled(node.closest(".form") ?? node.form ?? (beside?.matches(".form") ? beside : null));
      await work(event);
    } catch (error) {
      if (dirty) form.dataset.dirty = dirty;
      throw error;
    } finally {
      busy = false;
    }
  });
  node.addEventListener("click", node.run);
  return node;
}

/** A question with a chosen preselected answer, No unless said. Escape answers `null`. */
/** Yes, no or, on Escape, null. With `more` there is a third button that gives "all". */
export function ask(text, preselected = false, more = false) {
  return new Promise((resolve) => {
    const answer = (value) => { dialog.close(); dialog.remove(); resolve(value); };
    // The one that Enter gives stands out.
    const no = el("button", { type: "button", class: preselected ? "" : "main", "data-answer": "no", onclick: () => answer(false) }, "Nu");
    const yes = el("button", { type: "button", class: preselected ? "main" : "", "data-answer": "yes", onclick: () => answer(true) }, "Da");
    const dialog = el("dialog", { class: "question", oncancel: (e) => { e.preventDefault(); answer(null); } },
      el("p", {}, text), el("div", { class: "bar" }, no, yes,
        more ? el("button", { type: "button", "data-answer": "all", onclick: () => answer("all") }, "Da la toate") : null));
    document.body.append(dialog);
    dialog.showModal();
    (preselected ? yes : no).focus();
  });
}

export function field(label, name, value = "", props = {}) {
  const input = el("input", { name, value, autocomplete: "off", ...props });
  const node = el("label", {}, label, input);
  if (isDated(props.type)) dateBox(input);
  return node;
}
/** Marks what must be filled in a form that is not typed in a row. The star stands after the words:
 * at the far edge of a wide label it would read as that of the next field. */
export function starred(label) {
  const words = el("span", {}, label.firstChild.textContent, el("span", { class: "bad", "aria-hidden": "true" }, " *"));
  label.firstChild.replaceWith(words);
  return label;
}
/** Where the next group of further fields starts a line of its own. */
export const newLine = () => el("span", { class: "break" });
/** A field of a record that stands before the row of its table, as the date of a register. */
export function leading(node) {
  node.classList.add("leading");
  return node;
}
/** Says what is wrong beside the field itself and puts the cursor there. Throw what it returns:
 * the same words then stand in the message line too. */
export function wrong(input, text) {
  const label = input.closest("label") ?? input.parentElement;
  // A cell of a row is as high as the row: the words open the further fields under it.
  const under = label.matches(".form.inline > .cell") && label.parentElement.querySelector(":scope > .extras");
  const home = under || label;
  const fault = el("span", { class: "fault", role: "alert" }, text);
  const clear = () => { fault.remove(); input.removeAttribute("aria-invalid"); };
  home.querySelector(":scope > .fault")?.remove();
  if (under) under.prepend(fault); else home.append(fault);
  input.setAttribute("aria-invalid", "true");
  for (const kind of ["input", "change"]) input.addEventListener(kind, clear, { once: true });
  input.focus();
  // The words stand beside the field, so the line at the bottom does not say them again.
  return Object.assign(new Error(text), { shown: true });
}
/** Marks the field or list of a label as one that must be filled: it gets a star, and the save of its
 * form asks for it first. */
export function must(node) {
  node.querySelector("[name]").required = true;
  return node;
}
/** Stops a save at the first field that must be filled and is empty. */
function askFilled(form) {
  for (const input of form?.querySelectorAll(":is(input, select, textarea):required") ?? []) {
    // The typed box over a date or a list has no name: the field that it covers is asked about.
    if (!(input.name || input.dataset.line) || input.type === "checkbox" || input.readOnly || !input.matches(":enabled")) continue;
    const label = input.closest("label");
    // A free name stands behind the list of articles that shares its column in a row.
    const behind = label?.closest(".cell.behind");
    if (input.value.trim() || label?.hidden || !(behind ? form : input).checkVisibility({ visibilityProperty: true })) continue;
    const title = label?.dataset.title ?? ([...(label?.childNodes ?? [])].filter((n) => n.nodeType === Node.TEXT_NODE).map((n) => n.textContent).join(" ").trim() || input.getAttribute("aria-label"));
    const shown = behind ? [...form.querySelectorAll(":scope > .cell:not(.behind)")].find((cell) => cell.style.gridColumn === behind.style.gridColumn) : label;
    const cursor = input.classList.contains("under") || behind ? shown.querySelector(".combo, .date, input, select") : input;
    throw wrong(cursor, `Câmpul „${title}” este obligatoriu`);
  }
}
export function check(label, name, checked = false, props = {}) {
  return el("label", { class: "check" }, el("input", { type: "checkbox", name, checked, ...props }), label);
}
export function choice(label, name, options, value) {
  return el("label", {}, label, el("select", { name }, ...options.map(([v, t, record]) => el("option", { value: v, selected: v === value, ...optionData(record) }, t))));
}
export const values = (root) => Object.fromEntries([...root.querySelectorAll("[name]")].map((i) => [i.name, i.type === "checkbox" ? i.checked : i.value.trim()]));

const kindOf = (c) => [c.num ? "num" : "", c.box ? "box" : "", c.class ?? ""].filter(Boolean).join(" ");

/** How many cells are drawn at once: more would keep the user waiting. */
const CELLS = 5000;
const inSight = new IntersectionObserver((seen) => { for (const { target, isIntersecting } of seen) if (isIntersecting) target.more(); });
addEventListener("beforeprint", () => { for (const node of document.querySelectorAll(".grid")) node.model?.whole(); });

/**
 * A table with sortable headers, one selected row and quick search. `onselect` works with the
 * chosen record. `remember` only keeps it, so the table may choose the same one again when the
 * screen is drawn anew. `last` starts on the last record, as the lists of documents do, and
 * `group` names what belongs together with the chosen one. An `aside` table only chooses what
 * another one shows, so the common tools leave it alone.
 */
export function grid(columns, rows, { onselect, remember, total, rowClass, headers, selected, last = false, group, aside = false } = {}) {
  let sorted = null;
  let shown = rows;
  let filter = null;
  let current = rows.find((r) => selected?.(r)) ?? null;
  const visible = () => (filter ? shown.filter(filter) : shown);
  const body = el("tbody");
  // The totals stand at the bottom of the table, under the empty lines.
  const sums = total ? el("tr", { class: "total" }, ...columns.map((c) => el("td", { class: c.num ? "num" : "" }, c.total?.(total) ?? ""))) : null;
  const content = (value) => (value instanceof Node ? value : String(value ?? ""));
  // A long list is drawn around what is looked at; its ends draw more when they come in sight.
  const portion = Math.max(60, Math.ceil(CELLS / columns.length));
  let list = [];
  let drawn = [0, 0];
  let made = new Map();
  const line = (row) => {
    if (!made.has(row)) {
      const kind = rowClass?.(row) ?? "";
      // A row that stands out says why.
      const tr = el("tr", { class: kind, title: { low: "Stoc negativ sau sub stocul minim", draft: "Document nevalidat" }[kind], onclick: () => pick(tr, row) },
        ...columns.map((c) => el("td", { class: kindOf(c), title: c.tip?.(row) }, content(c.show(row)))));
      made.set(row, tr);
    }
    const tr = made.get(row);
    if (row === current) tr.setAttribute("aria-selected", "true"); else tr.removeAttribute("aria-selected");
    if (group) tr.classList.toggle("same", Boolean(current) && group(row) !== null && group(row) === group(current));
    return tr;
  };
  const rest = (count, where) => {
    const tr = el("tr", { class: "rest" }, el("td", { colspan: columns.length }, `încă ${count} rânduri ${where}`));
    tr.more = () => {
      if (!tr.isConnected || node.classList.contains("typing")) return;
      const [from, to] = drawn;
      const before = body.offsetHeight;
      if (where === "mai sus") {
        paint(from - portion, to);
        node.scrollTop += body.offsetHeight - before;
      } else paint(from, to + portion);
    };
    inSight.observe(tr);
    return tr;
  };
  /** Draws the lines from one place of the list to another. */
  const paint = (from, to) => {
    drawn = [Math.max(0, from), Math.min(list.length, Math.max(to, 0))];
    const [first, last] = drawn;
    for (const tr of body.querySelectorAll(":scope > .rest")) inSight.unobserve(tr);
    body.style.setProperty("--before", first);
    body.replaceChildren(...(first ? [rest(first, "mai sus")] : []), ...list.slice(first, last).map(line), ...(last < list.length ? [rest(list.length - last, "mai jos")] : []));
    // Totals are of the whole list, so they are not shown over a filtered one.
    if (sums) sums.hidden = Boolean(filter);
  };
  /** Sees to it that a line of the list is drawn, and gives it. */
  const reveal = (index) => {
    if (index < drawn[0] || index >= drawn[1]) paint(index - Math.floor(portion / 2), index + Math.ceil(portion / 2));
    return made.get(list[index]);
  };
  const render = () => {
    list = visible();
    made = new Map();
    const at = list.indexOf(current);
    if (at < portion) paint(0, portion); else paint(at - Math.floor(portion / 2), at + Math.ceil(portion / 2));
  };
  const pick = (tr, row) => {
    body.querySelector('[aria-selected="true"]')?.removeAttribute("aria-selected");
    tr.setAttribute("aria-selected", "true");
    current = row;
    if (!aside) app.activeGrid = node;
    if (group) for (const row_ of list.slice(...drawn)) line(row_);
    remember?.(row);
    onselect?.(row);
  };
  // A click on a title turns the order round; the quick search asks for the rising one.
  const sortBy = (column, index, direction = sorted?.column === column ? -sorted.direction : 1) => {
    sorted = { column, direction };
    const key = column.sort ?? column.show;
    shown = [...shown].sort((a, b) => {
      const [x, y] = [key(a), key(b)].map((value) => (value instanceof Node ? value.textContent : value));
      return direction * (typeof x === "number" ? x - y : String(x).localeCompare(String(y), "ro"));
    });
    titles.forEach((th, at) => { if (at === index) th.dataset.sorted = direction > 0 ? "up" : "down"; else delete th.dataset.sorted; });
    render();
  };
  render();
  const titles = columns.map((c, index) => el("th", { class: kindOf(c), title: c.hint, onclick: () => sortBy(c, index) }, c.title));
  const node = el("div", { class: aside ? "grid aside" : "grid", tabindex: "0" }, el("table", {}, el("thead", {},
    headers ?? null,
    el("tr", {}, ...titles)), body, sums && el("tfoot", {}, sums)));
  // Columns that stay at the left of a wide table: the second stands right after the first.
  const pinned = titles.filter((th) => th.classList.contains("pinned"));
  if (pinned.length) {
    const measure = new ResizeObserver(() => {
      node.style.setProperty("--first", `${pinned[0].offsetWidth}px`);
      node.style.setProperty("--pinned", `${pinned.reduce((sum, th) => sum + th.offsetWidth, 0)}px`);
    });
    for (const th of pinned) measure.observe(th);
  }
  // Up, down, the pages and the ends go from row to row, as in every table of a desktop program.
  node.addEventListener("keydown", (event) => {
    if (event.target !== node || event.altKey || event.ctrlKey) return;
    const list = visible();
    const page = Math.max(1, Math.floor(node.clientHeight / 21) - 2);
    const step = { ArrowUp: -1, ArrowDown: 1, PageUp: -page, PageDown: page, Home: -list.length, End: list.length }[event.key];
    if (!step || !list.length) return;
    event.preventDefault();
    const at = list.indexOf(current);
    move(Math.min(list.length - 1, Math.max(0, at < 0 ? 0 : at + step)), "nearest");
  });
  const cellText = (column, row) => {
    const value = column.show(row);
    // A field or a tick inside a cell exports what it holds.
    if (value instanceof HTMLInputElement) return value.type === "checkbox" ? (value.checked ? "da" : "") : value.value;
    return value instanceof Node ? value.textContent : String(value ?? "");
  };
  const contains = (row, text, column) => (column ? [column] : columns).some((c) => cellText(c, row).toLocaleLowerCase("ro").includes(text));
  const move = (index, block = "center") => {
    const tr = reveal(index);
    pick(tr, list[index]);
    tr.scrollIntoView({ block });
  };
  node.search = (text) => {
    const wanted = text.toLocaleLowerCase("ro");
    const index = visible().findIndex((r) => contains(r, wanted));
    if (wanted && index >= 0) move(index);
  };
  /** The reference program's quick search by a column: the table is put in its order and goes to the first
   * value that starts with the text. */
  node.locate = (text, column) => {
    if (!text) return;
    if (sorted?.column !== column || sorted.direction !== 1) sortBy(column, columns.indexOf(column), 1);
    const wanted = text.toLocaleLowerCase("ro");
    const index = visible().findIndex((r) => cellText(column, r).toLocaleLowerCase("ro").startsWith(wanted));
    if (index >= 0) move(index);
  };
  /** What the common buttons need to know about a table. */
  node.model = {
    columns, cellText, contains,
    rows: visible,
    selected: () => (visible().includes(current) ? current : null),
    /** Selects the next row after the selected one that passes, going round. */
    next(passes) {
      const list = visible();
      const from = list.indexOf(current);
      for (let step = 1; step <= list.length; step++) {
        const index = (from + step + list.length) % list.length;
        if (passes(list[index])) { move(index); return true; }
      }
      return false;
    },
    select(row) {
      const index = visible().indexOf(row);
      if (index >= 0) move(index);
    },
    filter(keep) { filter = keep; render(); },
    filtered: () => Boolean(filter),
    /**
     * Goes on where the table before this one stood: on the same record, or on the one that
     * was just added. A screen that says itself which record is selected keeps its word.
     * `chooses`: the table is the first one of its screen.
     */
    follow(before, chooses = false) {
      const key = (row) => row?.id ?? row?.code ?? row?.symbol;
      const old = before?.selected();
      // One record is always the current one, as in every table of the reference program.
      if (!current && !before && chooses && list.length) return last ? pick(reveal(list.length - 1), list.at(-1)) : pick(reveal(0), list[0]);
      if (!current && before && remember) {
        const known = new Set(before.all().map(key));
        const added = shown.filter((r) => key(r) !== undefined && !known.has(key(r)));
        const next = added.length === 1 && known.size ? added[0] : old && shown.find((r) => key(r) !== undefined && key(r) === key(old));
        // The record is gone: the one that took its place is the current one.
        const near = !next && old && chooses && list.length ? Math.min(before.rows().indexOf(old), list.length - 1) : -1;
        if (next && list.includes(next)) pick(reveal(list.indexOf(next)), next);
        else if (near >= 0) pick(reveal(near), list[near]);
      }
    },
    /** Scrolls to the selected record. */
    sight() { this.reveal()?.scrollIntoView({ block: "nearest" }); },
    all: () => shown,
    /** Draws the selected record, for a form that stands over its line. */
    reveal() { const at = list.indexOf(current); return at < 0 ? null : reveal(at); },
    /** Draws every line, for the printer. */
    whole() { if (drawn[1] - drawn[0] < list.length) paint(0, list.length); },
  };
  return node;
}
export const quickSearch = (table) => el("label", {}, "Căutare rapidă", el("input", {
  type: "search",
  oninput: (e) => table().search(e.target.value),
  // Enter goes to the record that was found.
  onkeydown: (e) => {
    const row = e.key === "Enter" && table().querySelector('[aria-selected="true"]');
    if (row) { e.preventDefault(); row.tabIndex = -1; row.focus(); }
  },
}));

/** A table with a panel at its right, which "Detalii" shows and "Listă" hides again. */
export const sided = (table, panel, state) => { panel.hidden = !state.details; return el("div", { class: "sided" }, table, panel); };
export function detailsButton(panel, state, shown = () => {}) {
  const set = (open) => {
    state.details = open;
    panel.hidden = !open;
    node.textContent = open ? "Listă" : "Detalii";
  };
  const node = button(state.details ? "Listă" : "Detalii", async () => {
    set(!state.details);
    if (state.details) await shown();
  });
  // Without a click of its own, which would take away what the screen has just said.
  node.close = () => set(false);
  return node;
}

export const text = (title, key) => ({ title, key, show: (r) => r[key] });
export const date = (title, key) => ({ title, key, show: (r) => roDate(r[key]), sort: (r) => r[key] });
export const amount = (title, read, total) => ({ title, num: true, show: (r) => zeroBlank(read(r)), sort: (r) => cents(read(r)), total: total && ((t) => money(total(t))) });
/** As `amount`, with the zeros that the reference program writes in its reports. */
export const summed = (title, read, total) => ({ ...amount(title, read, total), show: (r) => money(read(r)) });
export const flag = (title, key) => ({ title, key, box: true, show: (r) => (r[key] ? el("span", { class: "tick" }, "da") : "") });
export const decimal = (title, key, keep) => ({ title, key, num: true, show: (r) => money(short(r[key], keep)), sort: (r) => Number(r[key]) });
export const percent = (title, key) => ({ title, key, num: true, show: (r) => (r[key] === null ? "" : short(r[key])), sort: (r) => Number(r[key]) });
export const nameOf = (rows, id) => rows.find((r) => r.id === id)?.name ?? "";
export const nameColumn = (title, key, rows) => ({ title, key, show: (r) => nameOf(rows, r[key]) });
/** A column or a field that shows only when its list has something to choose from. */
export const ifAny = (rows, make) => (rows.length ? [make()] : []);
export const lookup = (label, name, rows, value) => choice(label, name, [["", ""], ...rows.map((r) => [String(r.id), `${r.code} ${r.name}`, r])], String(value ?? ""));
export const idOrNull = (value) => (value ? Number(value) : null);
export const nextCode = (list) => book("GET", `/next-code/${list}`);
/** Text inputs from `[key, label, props]`. A code can be typed only for a new record. */
export const inputs = (fields, record, isNew) => fields.map(([key, label, props]) =>
  field(label, key, record[key] ?? "", { ...(key === "code" ? { readonly: !isNew } : {}), ...props }));
export const orNull = (read, fields) => Object.fromEntries(fields.map(([key]) => [key, read[key] || null]));
export const withList = (fields) => fields.map(([key, label]) => [key, label, { list: "account-list" }]);

// The menu has the entries of the reference program, in its order and with its keys. What only this program
// has stands under "Altele". An underlined letter opens a menu together with Alt.
export const menu = [
  ["_Fișiere", [["suppliers", "_Furnizori", "F11"], ["customers", "_Clienți", "F12"], ["agents", "_Agenți"], null,
    ["accounts", "_Plan conturi"], ["warehouses", "_Gestiuni"], null,
    ["items", "_Articole", "F9"], ["itemTypes", "_Tipuri de articole / servicii"], null,
    ["groups", "G_rupe"], ["branches", "Fi_liale"], null,
    ["employees", "_Salariați"], null, ["leaveProgram", "_Ieșire"]]],
  ["_Operații", [["entries", "_Articole contabile"], null,
    ["purchases", "_Intrări", "F3"], ["sales", "I_eșiri", "F4"], null,
    ["purchasesFx", "Intrări - _valută"], ["salesFx", "Ieșiri - va_lută"], null,
    ["assets", "I_mobilizări"], null,
    ["transfers", "_Transferuri"], ["consumption", "_Bonuri de consum"], ["production", "_Producție"],
    ["group", "Alte operații c_u stocuri", [["stocktaking", "Inventariere"], ["objectUse", "Dare în folosință ob. inv."], ["disassembly", "Dezmembrări"],
      ["specialOperations", "Operații speciale"], ["adjustments", "Reglări descărcare"], ["priceChanges", "Schimbare preț de vânzare"]]], null,
    ["cash", "_Registru de casă", "F5"], ["advances", "_Deconturi"], ["bank", "_Jurnal de bancă", "F6"], ["cheques", "Cecuri, B_O emise/primite"], null,
    ["cashFx", "Re_gistru de casă - valută"], ["advancesFx", "De_conturi - valută"], ["bankFx", "Jurnal de _bancă - valută"], null,
    ["payroll", "_State salarii", "F7"], null,
    ["closing", "Î_nchidere lună"]]],
  ["_Situații - Listări", [["sheet", "Fișe con_turi"], null,
    ["balance", "_Balanțe"], ["ledger", "Carte _mare"], null,
    ["vat", "_Jurnale de cumpărări / vânzări"], null,
    ["supplierStatement", "Situație _furnizori"], ["customerStatement", "Situație _clienți"], ["chequeReport", "Situație cecuri / bi_lete la ordin"], null,
    ["journal", "_Registru jurnal"], ["inventory", "Registru _inventar"], ["statements", "Bila_nț"], ["saft", "_Declarația 406 (SAF-T)"], null,
    ["itemCard", "Fișe articol_e"], null,
    ["purchasesReport", "Situație _aprovizionări"], ["salesReport", "Situație _vânzări"], ["consumptionReport", "Situație cons_umuri"],
    ["objectsReport", "Situație _obiecte inventar"], ["productionReport", "Situație _producție"], null,
    ["stockStatus", "Situație _stocuri"], ["sgr", "Situație am_balaje SGR"], ["management", "Raport de _gestiune"]]],
  ["_Diverse", [["orders", "_Comenzi"], ["orderStatus", "Si_tuație comenzi"], null,
    ["contracts", "C_ontracte"], ["deferrals", "Cheltuieli / _venituri în avans"], null,
    ["importData", "_Import date"], null,
    ["workNorms", "_Normare"], ["perDiem", "_Diurne"], null,
    ["dashboards", "_Situații manageriale"], ["shareholders", "_Acționari"], null,
    ["vehicles", "_Mașini"], ["etransport", "e-T_ransport"], null,
    ["intrastat", "Declarația Intrastat"], ["declarations", "Declarația 205, 101, 710"], null,
    ["filings", "D_eclarații ANAF"],
    ["group", "Altele", [["efactura", "e-Facturi"], ["incomes", "Zilieri, drepturi de autor, arendă"], ["reges", "REGES"],
      ["pos", "Operare rapidă (POS)"], ["zReport", "Raport fiscal Z"], ["labels", "Etichete"]]]]],
  ["_Administrare", [["firms", "_Configurare societăți"], ["payrollSetup", "Configurare salarii"], null,
    ["numbering", "_Numere și serii"], null,
    ["users", "_Utilizatori"], null,
    ["maintenance", "Întreținere _BD"], null,
    ["approvals", "De _aprobat"], ["assistants", "Asistenți A_I"], ["apiAccess", "Acces AP_I"], null,
    ["saga", "Preluare din _SAGA C"], null,
    ["group", "Altele", [["opening", "Preluare date contabile"], ["openingStock", "Preluare stocuri inițiale"], ["log", "Jurnal operare"],
      ["companyInfo", "Informații generale"], ["autoAccounts", "Conturi automate"], ["settings", "Setări diverse"],
      ["tradeSettings", "Setări comerciale"], ["rates", "Cursuri valutare"]]]]],
  ["A_jutor", [["help", "_Manual de utilizare", "F1"], ["about", "Despre..."], null,
    ["reminders", "M_emento"], null, ["calculator", "_Calculator", "F8"]]],
];
/** Screens that share one window, as the pages of one window do in the reference program. */
const together = new Map([["companyInfo", "firms"], ["autoAccounts", "firms"], ["settings", "firms"], ["tradeSettings", "firms"], ["rates", "firms"]]);
export const windowOf = (name) => together.get(name) ?? name;
const adminOnly = new Set(["users", "log", "maintenance", "saga", "assistants", "apiAccess"]);
/** Open without a company. The company list is also where one is chosen. */
const anywhere = new Set(["firms", "users", "help", "about", "calculator", "saga", "approvals", "assistants", "apiAccess", "leaveProgram"]);
export const stockScreens = new Set(["agents", "items", "itemTypes", "sgr", "openingStock", "transfers", "consumption", "production", "stocktaking", "objectUse",
  "disassembly", "specialOperations", "adjustments", "priceChanges", "itemCard", "stockStatus", "purchasesReport", "salesReport",
  "consumptionReport", "objectsReport", "productionReport"]);
const agentScreens = new Set(["suppliers", "customers", "purchases", "sales"]);
/** What a company that uses only the stock part does not see. */
const accountingScreens = new Set(["entries", "payroll", "assets", "sheet", "balance", "ledger", "inventory", "statements"]);
/** The server enforces the rights. This only greys out what it would refuse. */
export function allowed(name) {
  const user = app.user;
  if (!user) return false;
  if (name !== "firms" && !user.admin && (adminOnly.has(name) || user.denied_screens.includes(name))) return false;
  if (!user.admin && (user.kind === "agent" || user.limits?.own_only) && !anywhere.has(name) && !agentScreens.has(name)) return false;
  if (anywhere.has(name)) return true;
  if (app.options?.disable_stock && stockScreens.has(name)) return false;
  if (app.options?.disable_accounting && accountingScreens.has(name)) return false;
  // Before the takeover of the opening data only "Administrare" and "Ajutor" are open.
  return Boolean(app.firm && (app.start || beforeTakeover.has(name)));
}
const flat = (items) => items.flatMap((item) => (item?.[0] === "group" ? flat(item[2]) : [item]));
const beforeTakeover = new Set(menu.filter(([title]) => title === "_Administrare" || title === "A_jutor")
  .flatMap(([, items]) => flat(items)).filter(Boolean).map(([name]) => name));
export const shortcuts = new Map(menu.flatMap(([, items]) => flat(items)).filter((item) => item?.[2]).map(([name, , key]) => [key, name]));

const letterOf = (label) => (label.includes("_") ? label[label.indexOf("_") + 1].toLowerCase() : undefined);
function menuItem(item) {
  if (!item) return el("hr");
  const [name, label, shortcut] = item;
  if (name === "branches" && !app.options?.has_branches) return null;
  // Without the stock screens their entries are gone from the menu, as in the reference program.
  if (app.options?.disable_stock && stockScreens.has(name)) return null;
  if (name === "priceChanges" && !app.sale_prices) return null;
  if (name === "group") return el("details", { class: "sub", "data-letter": letterOf(label) }, el("summary", {}, ...underlined(label)), el("div", {}, ...shortcut.map(menuItem).filter(Boolean)));
  return el("button", {
    type: "button",
    disabled: !allowed(name),
    "data-shortcut": shortcut,
    "data-letter": letterOf(label),
    "aria-keyshortcuts": shortcut,
    onclick: guarded(() => {
      closeMenus();
      return actions[name] ? actions[name]() : open(name, { menu: true });
    }),
  }, icon(name), el("span", {}, ...underlined(label)));
}
export function closeMenus() {
  for (const node of document.querySelectorAll("nav details[open]")) node.open = false;
}

/** What waits for the user, beside the menu. */
function drawLinks() {
  const link = (name, label, count) => (allowed(name) ? [el("button", { type: "button", class: count ? "waits" : "", onclick: guarded(() => open(name)) }, `${label} (${count})`)] : []);
  $("links").replaceChildren(...(app.firm ? [...link("efactura", "e-Facturi", app.waiting ?? 0), ...link("reminders", "Alerte", app.alerts ?? 0),
    ...(app.asked ? link("approvals", "De aprobat", app.asked) : [])] : []));
}

export function drawMenu() {
  drawLinks();
  // A menu that the user has just opened stays open.
  const opened = new Set([...document.querySelectorAll("#menu details[open] > summary")].map((node) => node.textContent));
  $("menu").replaceChildren(...menu.map(([title, items]) => el("details", { name: "menu", "data-key": title[title.indexOf("_") + 1].toLowerCase() },
    el("summary", {}, ...underlined(title)), el("div", {}, ...items.map(menuItem).filter(Boolean)))));
  for (const node of document.querySelectorAll("#menu summary")) if (opened.has(node.textContent)) node.parentElement.open = true;
  const month = app.closing ? monthTitle(app.closing.month) : app.firm ? "Preluare nevalidată" : "";
  $("firm").textContent = app.firm ? `${app.firm.code} ${app.firm.name} | ${month}` : "Nicio societate selectată";
  $("firm").title = app.closing ? `${$("firm").textContent} (luna de lucru)` : $("firm").textContent;
  document.title = app.firm ? `LibreConta - ${app.firm.name}` : "LibreConta";
}
export async function refresh() {
  if (!app.firm) return drawMenu();
  // Beside the first request, so the menu is not drawn any later for it.
  const state = await book("GET", "/state");
  Object.assign(app, state);
  app.alerts = allowed("reminders") ? (await book("GET", "/alerts")).length : 0;
  app.asked = await hooks.waiting?.() ?? 0;
  app.accounts = await book("GET", "/accounts");
  const setup = await book("GET", "/company-options");
  app.options = setup.options;
  app.auto = setup.accounts;
  $("account-list").replaceChildren(...app.accounts.map((a) => el("option", { value: a.symbol }, a.name)));
  $("unit-list").replaceChildren(...(await book("GET", "/units")).map(({ unit, name }) => el("option", { value: unit }, name)));
  drawMenu();
}

export async function choose(firm, day = iso(today)) {
  const another = app.firm?.code !== firm.code;
  if (another) {
    closeAll(["firms", "saga"]);
    Object.assign(app, remembered());
    // What stays open is also about the company that is worked in.
    for (const win of windows) if (win.key === "saga") win.stale = true;
  }
  app.firm = firm;
  app.options = null;
  await refresh();
  // The interval of the lists starts as in the reference program: four months before the month of work, without
  // an end. Books that are further behind start with the month they have reached.
  if (another) {
    const start = iso(new Date(Number(day.slice(0, 4)), Number(day.slice(5, 7)) - 5, 1));
    const reached = app.closing ? `${app.closing.month}-01` : start;
    app.from = reached < start ? reached : start;
    app.to = "9999-12-31";
  }
  hooks.entered?.();
}
/** The last day that a page about "until now" is of: today, or the end of an interval that is over. */
export const until = () => (app.to && app.to < iso(today) ? app.to : iso(today));
const inInterval = (day) => !(app.from && day < app.from) && !(app.to && day > app.to);
/** The date a new document starts with: today when the interval of work has it, as in the
 * reference program. Else the last day of the month of work, when the interval has that one, or
 * else the day of the interval that is nearest to today. */
export function newDate() {
  const now = iso(today);
  if (inInterval(now)) return now;
  const month = app.closing?.month;
  const end = month && iso(new Date(Number(month.slice(0, 4)), Number(month.slice(5)), 0));
  if (end && inInterval(end)) return end;
  return app.from > now ? app.from : app.to;
}
/** Beside the date of a record that is typed: a date outside the month of work says so. */
function otherMonth(input) {
  const form = input.closest("form");
  if (!form?.querySelector("button.main")) return;
  let note = form.querySelector(".other-month");
  const month = app.closing?.month;
  if (!month || !input.value || input.value.startsWith(month)) return note?.remove();
  if (!note) {
    note = el("span", { class: "note other-month", role: "status" });
    const label = input.closest("label");
    // A date typed in the row has its note under the row, at its own end of it.
    if (label.matches(".cell")) form.querySelector(":scope > .extras").prepend(note);
    else label.after(note);
  }
  note.textContent = `altă lună decât cea de lucru (${monthTitle(month)})`;
}
// Once the form stands whole: the frame puts it into its row after the date is first drawn.
watch.drawn = (input) => { if (input.name === "date") requestAnimationFrame(() => otherMonth(input)); };

/** Asks about a form of a window, or of a panel given as `{ root }`, that was typed in and not
 * saved. False means: stay here. */
export async function leave(win) {
  for (let form; (form = win.root?.querySelector(".form[data-dirty]")); ) {
    const keep = await ask("Doriți păstrarea modificărilor?", true);
    if (keep === null) return false;
    if (!keep) delete form.dataset.dirty;
    else {
      await form.querySelector("button.main").run(new Event("click"));
      if (form.isConnected && form.dataset.dirty) return false;
    }
  }
  return true;
}
rules.closing = leave;
// Only typing counts: `change` also fires when a dialog takes the focus from a saved field.
document.addEventListener("input", (event) => {
  const form = event.target.closest?.(".screen .form");
  if (form?.querySelector("button.main") && event.target.matches("[name], [data-line], [list]")) form.dataset.dirty = "1";
});
window.addEventListener("beforeunload", (event) => {
  if (document.querySelector(".screen .form[data-dirty]")) event.preventDefault();
});

const busy = (win) => Boolean(win.root?.querySelector(".form[data-dirty], .form button.main ~ button, .form.inline"));
rules.activated = (win, switched) => {
  hooks.fronted?.(win.root);
  // Another window can have changed what this one shows.
  if (switched && win.seen !== undefined && win.seen !== app.changes && !busy(win) && win.root) win.stale = true;
};
/** Shows again a window that was behind, when something has changed since. */
const freshen = () => guarded(async () => {
  const win = front();
  if (!win?.stale || busy(win)) return;
  win.stale = false;
  await open(win.name);
})();
rules.freshen = freshen;

/**
 * Opens a screen in its window, or draws it again there. Each opening draws into an element
 * of its own, which takes the place of the old one when it first shows. An earlier opening
 * that is still waiting for its data then shows nowhere.
 */
let openings = 0;
/** After a question that a window asks before it shows: it comes in front of what was drawn meanwhile. */
export const answered = (win) => { win.asked = ++openings; };
export async function open(name, given = null) {
  // A screen that only shows itself again leaves the menu that the user has just opened.
  if (name !== app.screen) closeMenus();
  const key = windowOf(name);
  const win = windows.find((w) => w.key === key) ?? make(key);
  if (!(await leave(win))) return;
  const root = el("div", { class: "screen", role: "region", tabindex: "-1" });
  root.win = win;
  win.latest = root;
  // What this opening asks for: a period, an account, or that it comes from the menu.
  win.given = given ?? {};
  if (given?.span) win.span = { ...given.span };
  win.asked = ++openings;
  drawing.add(win);
  const before = win.name;
  win.name = app.screen = name;
  try {
    await screens[name](root);
  } catch (error) {
    if (win.latest === root) win.name = before;
    app.screen = front()?.name ?? null;
    throw error;
  }
  if (root.isConnected && front() === win && !root.contains(document.activeElement)) root.focus({ preventScroll: true });
}
export function show(root, title, ...content) {
  // The takeover of balances in a currency colours the screen; no other screen keeps it.
  root.classList.remove("foreign");
  root.replaceChildren(el("h1", {}, title), ...content.filter(Boolean));
  const { win } = root;
  if (win && root === win.latest) {
    win.seen = app.changes;
    win.stale = false;
    win.entitle(title, win.name);
    if (!root.isConnected) {
      const before = win.root && win.root.screen === win.name ? [...win.root.querySelectorAll(".grid")].map((g) => g.model) : [];
      root.screen = win.name;
      const isNew = !win.node.isConnected;
      const ahead = front();
      fill(win, root);
      // One that is drawn again comes in front too: the user has asked for it. One that waited
      // long for its data stays behind what was opened meanwhile.
      if (ahead && ahead !== win && ahead.asked > win.asked) activate(ahead);
      else if (!isNew && front() !== win) activate(win);
      const tables = [...root.querySelectorAll(".grid")];
      const first = tables.find((node) => !node.matches(".aside"));
      tables.forEach((node, at) => node.model?.follow(before[at], node === first));
      requestAnimationFrame(() => { for (const node of tables) if (node.isConnected) node.model?.sight(); });
    }
  }
  hooks.shown?.(root, title);
}
/** Closes the window in front, as Escape and "Ieșire" do. */
export async function leaveScreen() {
  const win = front();
  if (win && !win.minimized) await closeWindow(win);
}

export function period(reload, ...extra) {
  const bar = el("div", { class: "bar" },
    field("De la", "from", app.from, { type: "date" }),
    field("Până la", "to", app.to, { type: "date" }),
    ...extra);
  bar.addEventListener("change", guarded(async (event) => {
    if (event.target.type === "search") return;
    const read = values(bar);
    app.from = read.from;
    app.to = read.to;
    await reload(read);
  }));
  return bar;
}

export const kinds = ["Diverse", "Intrări", "Ieșiri", "Cecuri/BO", "Amortizare", "Casa", "Banca", "Deconturi", "Casa - valută", "Banca - valută", "Salarii", "Închidere", "Preluare", "Export", "Import", "TVA - plată", "TVA - încasare"];
$("kind-list").replaceChildren(...kinds.map((k) => el("option", { value: k })));

/** Adds the `%` row that shows the total of each compound entry. */
export function withHeaders(rows) {
  const shown = [];
  const headers = new Set();
  const sums = new Map();
  for (const e of rows) if (e.compound !== null) sums.set(e.compound, (sums.get(e.compound) ?? 0) + cents(e.amount));
  for (const e of rows) {
    if (e.compound === null) { shown.push(e); continue; }
    if (!headers.has(e.compound)) {
      headers.add(e.compound);
      const sum = (sums.get(e.compound) / 100).toFixed(2);
      shown.push({ ...e, header: true, amount: sum, explanation: e.header_explanation, ...(e.header_side === "D" ? { credit: "%" } : { debit: "%" }) });
    }
    shown.push({ ...e, line: true, ...(e.header_side === "D" ? { debit: "" } : { credit: "" }) });
  }
  return shown;
}
/** `afterSum` are further columns between the sum and the explanation. */
export const entryGrid = (rows, options, afterSum = []) => grid([date("Data", "date"), text("Nr. document", "document"), text("Cont debit", "debit"), text("Cont credit", "credit"),
  amount("Suma", (e) => e.amount), ...afterSum, text("Explicație", "explanation"), text("Tip", "kind")], rows, options);
