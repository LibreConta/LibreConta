// The table that the forms of the statements and their notes share: section rows, cells that
// can be typed over, and the window with the formulas of a row.
import { panel } from "./common.js";
import { ask, book, button, el, guarded, money, say, typed } from "./ui.js";

export const group = (n) => (n === null ? "" : String(n).replace(/\B(?=(\d{3})+(?!\d))/g, "\u00a0"));
/** An amount as the table shows it: whole lei, or hundredths for bani and indicators. */
export const shown = (n, hundredths) => (n === null || !hundredths ? group(n) : money((n / 100).toFixed(2)));

const syntax = [
  "(5121, d) sau (401, c) este soldul debitor sau creditor al contului. La conturile din clasele 6 și 7, d și c sunt rulajele anului, fără închideri.",
  "(401.00001, c) este soldul unui analitic. (4428.M, c) este TVA neexigibilă din mărfurile ținute la preț de vânzare.",
  "r9 este rândul 9 din același formular, iar r6a rândul 6a. Se poate scrie și o sumă în lei întregi.",
  "Termenii se adună cu + și se scad cu -. max(r1 - r2, 0) păstrează numai rezultatul pozitiv.",
];
const parts = ["Sold inițial", "Creșteri", "Reduceri", "Sold final"];

/** The formulas of a row, to be seen and changed. `place` names the form and the entity. */
function formulas(row, place, title, reload) {
  const many = row.formulas.length > 1;
  const wrong = el("p", { class: "bad", role: "alert" });
  const boxes = row.formulas.map((text, at) => {
    const box = el("textarea", { rows: many ? 2 : 5, spellcheck: "false", "aria-label": many ? parts[at] : "Formula", placeholder: many && at === 3 ? "gol: sold inițial + creșteri - reduceri" : "" });
    box.value = text;
    return box;
  });
  const save = async () => {
    wrong.textContent = "";
    let changed = 0;
    try {
      for (const [at, box] of boxes.entries()) {
        if (box.value.trim() === row.formulas[at]) continue;
        await book("PUT", "/statements/formula", { entity: place.entity, form: place.form, code: row.code, column: at, formula: box.value });
        changed += 1;
      }
    } catch (error) {
      // The message of the program would stand behind this window.
      wrong.textContent = error.message;
      if (changed) await reload();
      return;
    }
    dialog.close();
    // A typed amount stays over the formula until the user lets it go.
    const held = row.typed.flatMap((is, column) => (is ? [column] : []));
    if (changed && held.length && await ask(`Rândul ${row.number} are o sumă scrisă de mână, care acoperă formula. Renunțați la ea?`, true)) {
      for (const column of held) await book("PUT", "/statements/value", { end: place.end, entity: place.entity, form: place.form, code: row.code, column, value: null });
    }
    await reload();
    if (changed) say(`Formula rândului ${row.number} a fost salvată`);
  };
  const own = row.formulas.some((text, at) => text !== row.standard[at]);
  const dialog = panel(`Expresie de calcul, rândul ${row.number}`,
    el("p", { class: "note" }, `${title}: ${row.label}`),
    el("div", { class: "formulas" }, ...boxes.map((box, at) => el("label", {}, many ? parts[at] : "Formula", box))),
    wrong,
    own ? el("p", { class: "note" }, `Formula standard: ${row.standard.map((text, at) => (many ? `${parts[at]}: ${text || "gol"}` : text || "gol")).join("; ")}`) : "",
    el("details", {}, el("summary", {}, "Cum se scrie o formulă"), el("ul", {}, ...syntax.map((line) => el("li", {}, line)))),
    el("div", { class: "bar" },
      button("_Salvez", save, { class: "main" }),
      button("Formula standard", () => { for (const [at, box] of boxes.entries()) box.value = row.standard[at]; }),
      button("Renunț", () => dialog.close())));
  boxes[0].focus();
}

/**
 * The rows of a form or of a note. `place` is `{ end, entity, form }`; `titles` are the names
 * of the columns; `first` names the first column.
 */
export function sheet({ rows, titles, place, title, reload, hundredths = false, detail = "", first = "Nr." }) {
  const columns = titles.map((name, at) => ({ name, at })).filter((c) => rows.some((r) => r.open[c.at] || r.values[c.at] !== null));
  const buttons = rows.some((r) => r.formulas.length);
  const read = (entered) => {
    const value = Number(typed(entered));
    const whole = hundredths ? Math.round(value * 100) : value;
    if (!Number.isInteger(whole)) throw new Error("Sumele din bilanț sunt în lei întregi");
    return whole;
  };
  const cell = (row, column) => el("input", {
    class: `cell${row.typed[column] ? " typed" : ""}`,
    "data-row": `${row.code}.${column}`,
    value: shown(row.values[column], hundredths),
    inputmode: "decimal",
    "aria-label": `rd. ${row.number}, ${titles[column]}`,
    title: row.typed[column] ? "Valoare tastată. Ștergeți-o pentru a reveni la calcul." : row.detail,
    onchange: guarded(async (event) => {
      const entered = event.target.value.trim();
      await book("PUT", "/statements/value", { ...place, code: row.code, column, value: entered === "" ? null : read(entered) });
      await reload();
    }),
  });
  const changed = (row) => row.formulas.some((text, at) => text !== row.standard[at]);
  const heading = (h) => el("tr", { class: "heading" },
    el("th", { colspan: h.columns.length ? 2 : 2 + columns.length + (detail ? 1 : 0) + (buttons ? 1 : 0), scope: "colgroup" }, h.text),
    ...(h.columns.length ? columns.map((c) => el("th", { class: "num" }, h.columns[c.at] ?? "")) : []),
    ...(h.columns.length && buttons ? [el("th", {}, "")] : []));
  return el("div", { class: "grid" }, el("table", { class: columns.length > 5 ? "statement many" : "statement" },
    el("thead", {}, el("tr", {}, el("th", {}, "Denumire"), el("th", {}, first), ...columns.map((c) => el("th", { class: "num" }, c.name)),
      ...(detail ? [el("th", {}, detail)] : []), ...(buttons ? [el("th", {}, "")] : []))),
    el("tbody", {}, ...rows.flatMap((row) => [...row.above.map(heading), el("tr", { class: row.total ? "sum" : "" },
      el("td", { class: row.label.startsWith("- ") ? "part" : "" }, row.label), el("td", { class: "no" }, row.number),
      ...columns.map((c) => el("td", { class: "num" }, row.open[c.at] ? cell(row, c.at) : shown(row.values[c.at], hundredths))),
      ...(detail ? [el("td", { class: "how" }, row.detail)] : []),
      ...(buttons ? [el("td", {}, row.formulas.length ? el("button", {
        type: "button", class: changed(row) ? "changed" : "", "aria-label": `Formula rd. ${row.number}`,
        title: `${changed(row) ? "Formulă modificată. " : ""}${row.formulas.filter(Boolean).join("; ") || "fără formulă"}`,
        onclick: () => formulas(row, place, title, reload),
      }, "...") : "")] : []))]))));
}
