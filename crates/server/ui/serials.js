// `Serii`: the serial numbers of a line with their explanations. What comes in is typed,
// pasted or read from a file; what goes out is ticked in the list of what is in stock.
import { api } from "./auth.js";
import { download, formats } from "./export.js";
import { panel, small, table, tickBox } from "./panel.js";
import { app, book, button, el, guarded, query, say } from "./ui.js";

/** The cells of a block that a spreadsheet put on the clipboard. */
export const pastedRows = (text) => text.split(/\r?\n/).map((line) => line.split("\t").map((cell) => cell.trim())).filter((cells) => cells.some(Boolean));

/**
 * The window of the serial numbers of one line. `saved` are those it has; `free`, for a line
 * that takes pieces out, those that are in stock. `path` takes the list when it is saved.
 */
export function serialWindow(holder, { name, code = "", saved, free = null, path, done = () => {} }) {
  const out = free !== null;
  const rows = [];
  const list = el("div", { class: "wide" });
  const find = (serial) => rows.find((r) => r.serial.value.trim() === serial);
  const add = ({ serial = "", explanation = "" } = {}, ticked = true) => {
    const known = serial && find(serial);
    if (known) {
      known.ok.checked ||= ticked;
      known.explanation.value ||= explanation;
      return known;
    }
    const row = { serial: small("Serie", serial, { size: "22" }), explanation: small("Explicație", explanation, { size: "34", maxlength: "250" }), ok: tickBox(`Ok ${serial}`, ticked) };
    rows.push(row);
    return row;
  };
  const draw = () => {
    list.replaceChildren(table([...(out ? ["Ok"] : []), "Serie", "Explicație", ""], rows.map((row) => [...(out ? [row.ok] : []), row.serial, row.explanation,
      button("Șterg seria", () => { rows.splice(rows.indexOf(row), 1); draw(); })])));
  };
  for (const s of saved) add(s);
  for (const s of free ?? []) add(s, false);
  if (!rows.length) add();
  const chosen = () => rows.filter((r) => r.ok.checked && r.serial.value.trim()).map((r) => ({ serial: r.serial.value.trim(), explanation: r.explanation.value.trim() }));
  const taken = (found) => {
    // The empty row that waits for typing gives its place.
    for (const row of rows.filter((r) => !r.serial.value.trim())) rows.splice(rows.indexOf(row), 1);
    for (const s of found) add(s);
    draw();
    say(`Serii citite: ${found.length}. Verificați-le și salvați`);
  };
  const file = el("input", { type: "file", accept: ".xlsx,.xls,.csv,.txt,.dbf", "aria-label": "Fișierul cu serii", hidden: true });
  file.addEventListener("change", guarded(async () => {
    if (!file.files.length) return;
    const [source] = file.files;
    file.value = "";
    taken(await api("POST", `/api/companies/${app.firm.code}/goods/serials${query({ file: source.name })}`, source));
  }));
  const pasted = el("textarea", { rows: "2", "aria-label": "Lipire din foaia de calcul" });
  pasted.addEventListener("input", () => {
    const found = pastedRows(pasted.value).map(([serial, explanation]) => ({ serial, explanation }));
    // One line is still being typed until Enter ends it.
    if (!pasted.value.includes("\n") && !pasted.value.includes("\t")) return;
    pasted.value = "";
    taken(found.filter((s) => s.serial));
  });
  const exported = () => {
    const [, make] = formats.xlsx;
    download(make({ titles: ["serie", "explicatie"], numeric: [false, false], rows: chosen().map((s) => [s.serial, s.explanation]) }), "serii.xlsx");
  };
  panel(holder, `Serii ${name}${code ? ` (${code})` : ""}`, [
    out ? el("p", { class: "note wide" }, free.length ? "Bifați seriile care ies." : "Articolul nu are serii în stoc.") : null,
    list,
    el("div", { class: "bar wide" }, button("Adaug serie", () => { add().ok.checked = true; draw(); rows.at(-1).serial.focus(); }), button("Import din fișier", () => file.click()), file, button("Export serii", exported)),
    el("label", { class: "wide" }, "Lipire din foaia de calcul (serie, explicație)", pasted),
    el("p", { class: "note wide" }, "Fișierul are coloanele serie și explicatie. Fără aceste nume se iau primele două coloane."),
  ], async () => {
    await book("PUT", path, { serials: chosen() });
    holder.replaceChildren();
    say("Seriile au fost salvate");
    await done();
  });
  draw();
  list.querySelector("input:not([type=checkbox])")?.focus();
}
