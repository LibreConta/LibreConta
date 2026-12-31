// Forms, tables with ticks and printing, shared by the screens of the trade extensions.
import { keepFile } from "./saving.js";
import { button, el, hooks, values } from "./ui.js";

/** A form in `holder` with Save and Cancel. `save` gets the typed values and the form. */
export function panel(holder, title, nodes, save, label = "_Salvez") {
  const form = el("form", { class: "form" }, ...nodes.filter(Boolean));
  form.append(el("div", { class: "bar" },
    button(label, () => save(values(form), form), { class: "main" }),
    button("_Renunț", () => holder.replaceChildren())));
  holder.replaceChildren(...(title ? [el("h2", {}, title)] : []), form);
  form.querySelector("input:not([readonly]), select")?.focus();
  return form;
}

/** A plain table. A cell can be text or a node. */
export function table(head, rows, rowClass) {
  return el("div", { class: "grid" }, el("table", {}, el("thead", {}, el("tr", {}, ...head.map((t) => el("th", {}, t)))),
    el("tbody", {}, ...rows.map((cells, i) => el("tr", { class: rowClass?.(i) ?? "" },
      ...cells.map((c) => el("td", {}, c instanceof Node ? c : String(c ?? ""))))))));
}

export const tickBox = (label, checked = false, onchange) => el("input", { type: "checkbox", "aria-label": label, checked, onchange });
export const small = (label, value = "", props = {}) => el("input", { "aria-label": label, value, size: "9", ...props });

/** A radio-like bar of tabs. */
export const tabBar = (tabs, active, choose) => el("div", { class: "bar" },
  ...tabs.map(([key, label]) => button(label, () => choose(key), { "aria-pressed": String(key === active) })));

/** Prints only the given content, after the print window when this browser asks for it.
 * `setup` can give the paper, `A5` for half a page, and the number of copies. */
export function printWith(setup, ...content) {
  const wanted = content.filter(Boolean);
  if (!hooks.printWindow?.(wanted, setup)) toPrinter(...copied(wanted, setup.copies));
}
export const printSheet = (...content) => printWith({}, ...content);

/** So many copies of the content, each to start on a page of its own. */
export function copied(content, copies = 1) {
  if (copies <= 1) return content;
  return Array.from({ length: copies }, () => el("div", { class: "copy" }, ...content.map((node) => node.cloneNode(true))));
}

/** Puts the content on the print sheet and hands it to the browser. */
export function toPrinter(...content) {
  document.querySelector("body > .sheet")?.remove();
  const sheet = el("div", { class: "sheet" }, ...content.filter(Boolean));
  document.body.append(sheet);
  document.body.classList.add("printing");
  const done = () => {
    document.body.classList.remove("printing");
    removeEventListener("afterprint", done);
  };
  addEventListener("afterprint", done);
  print();
  return sheet;
}

/** Saves a text as a file of the user. */
export function download(name, text) {
  keepFile(new Blob([text], { type: "text/plain" }), name);
}

/**
 * A quantity, price or rate as typed. The server reads both `1.5` and `1,5`, while
 * `typed` is for money and would take `5.000` for five thousand.
 */
export const raw = (text) => text.trim() || "0";

export const sum = (rows, read) => (rows.reduce((total, r) => total + Math.round(Number(read(r)) * 100), 0) / 100).toFixed(2);
