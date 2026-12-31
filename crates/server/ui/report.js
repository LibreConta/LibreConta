// The head of a report as the reference program has it: its own period, apart from the interval of the lists,
// with the month, the year and the two arrows beside the dates, and the lists that narrow it.
import { preferences } from "./general.js";
import { app, optionData, el, field, guarded, iso, monthNames, open, today, values, newDate } from "./ui.js";

const two = (n) => String(n).padStart(2, "0");
/** The whole month that begins `step` months after the one of `day`. */
function monthOf(day, step = 0) {
  const first = new Date(Number(day.slice(0, 4)), Number(day.slice(5, 7)) - 1 + step, 1);
  return { from: iso(first), to: iso(new Date(first.getFullYear(), first.getMonth() + 1, 0)) };
}
/** Opens the sheet of an account on a period, or for one date on its month, as the reference program does from a document. */
export async function openSheet(account, when) {
  await open("sheet", { account, span: typeof when === "string" ? monthOf(when) : when });
}

/**
 * The period of the report in this window. A window that has just been opened starts on the
 * month of a new document (`newDate`), or, with that preference, each opening from the menu on the interval.
 */
export function spanOf(root) {
  const { win } = root;
  const follows = preferences().interval && app.from;
  if (follows && win.given.menu) win.span = null;
  win.given = { ...win.given, menu: false };
  win.span ??= follows ? ofInterval() : monthOf(newDate());
  return win.span;
}
/** The interval as a report can take it: with an end, and within one year. */
function ofInterval() {
  const to = app.to.startsWith("9999") ? iso(today) : app.to;
  const january = `${to.slice(0, 4)}-01-01`;
  return { from: app.from < january || app.from > to ? january : app.from, to };
}

/** The dates with the month, the arrows and the year; `changed` runs after each new period. */
export function periodFields(span, changed) {
  const from = field("De la", "from", span.from, { type: "date" });
  const to = field("Până la", "to", span.to, { type: "date" });
  const set = (next) => guarded(async () => {
    Object.assign(span, next);
    from.querySelector("[name]").value = span.from;
    to.querySelector("[name]").value = span.to;
    await changed();
  })();
  const whole = monthOf(span.from).from === span.from && monthOf(span.from).to === span.to;
  const month = el("select", { class: "month", "aria-label": "Luna" }, ...(whole ? [] : [el("option", { value: "", selected: true }, "")]),
    ...monthNames.map((name, at) => el("option", { value: two(at + 1), selected: whole && Number(span.from.slice(5, 7)) === at + 1 }, name)));
  const now = Number(span.from.slice(0, 4));
  const last = Math.max(now, today.getFullYear()) + 1;
  const year = el("select", { class: "year", "aria-label": "Anul" }, ...Array.from({ length: last - Math.min(now, today.getFullYear() - 10) + 1 }, (_, at) => last - at)
    .map((n) => el("option", { value: n, selected: n === now }, n)));
  // Without a whole month the year moves both dates.
  const inYear = (day) => { const moved = `${year.value}${day.slice(4)}`; return moved.endsWith("-02-29") ? monthOf(moved.slice(0, 8) + "01").to : moved; };
  month.addEventListener("change", (e) => { e.stopPropagation(); if (month.value) set(monthOf(`${year.value}-${month.value}-01`)); });
  year.addEventListener("change", (e) => { e.stopPropagation(); set(whole ? monthOf(`${year.value}-${span.from.slice(5)}`) : { from: inYear(span.from), to: inYear(span.to) }); });
  const arrow = (sign, step, title) => el("button", { type: "button", class: "arrow", title, "aria-label": title, onclick: () => set(monthOf(span.from, step)) }, sign);
  const node = el("span", { class: "when" }, from, to, month, el("span", { class: "arrows" }, arrow("▲", -1, "Luna precedentă"), arrow("▼", 1, "Luna următoare")), year);
  node.addEventListener("change", (e) => { e.stopPropagation(); if (e.target.name) set({ from: from.querySelector("[name]").value || span.from, to: to.querySelector("[name]").value || span.to }); });
  return node;
}

/**
 * The bar of a report: the period at the left, the lists beside it in the order given. Each
 * change runs `reload` with the values of the bar.
 */
export function periodOf(root, reload, ...extra) {
  const parts = extra.flat().filter(Boolean);
  const lists = parts.filter((node) => node.matches("label:not(:has([type=search]))"));
  const bar = el("div", { class: "bar" }, periodFields(spanOf(root), () => reload(values(bar))),
    ...(lists.length ? [el("div", { class: "lists" }, ...lists)] : []), ...parts.filter((node) => !lists.includes(node)));
  bar.addEventListener("change", guarded(async (event) => {
    if (event.target.type !== "search") await reload(values(bar));
  }));
  return bar;
}

/** A list whose first entry says what it is about, as "Toate gestiunile"; its name is only read aloud. */
export function pick(label, name, all, options, value, props = {}) {
  return el("label", { class: "bare" }, el("span", { class: "sr" }, label),
    el("select", { name, title: label, ...props }, ...[["", all], ...options].map(([v, t, record]) => el("option", { value: v, selected: v === String(value ?? ""), ...optionData(record) }, t))));
}

/** Sums in boxes with their names, as under and over the tables of the reference program. */
export const boxes = (...pairs) => el("div", { class: "boxes" }, ...pairs.filter(Boolean).map(([name, value]) => el("span", {}, name, el("output", {}, value))));
