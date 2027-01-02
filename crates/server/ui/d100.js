// Declaration 100 with the whole list of obligations of ANAF, and its correction, declaration 710.
import { declarationButtons } from "./files.js";
import { taxOrderWindow } from "./tax-orders.js";
import { made } from "./tax.js";
import { app, ask, book, button, cents, check, el, field, grid, guarded, monthTitle, open, quickSearch, roDate, say, short, typed, values } from "./ui.js";

const label = (row) => `${row.position ? `${String(row.position).padStart(3, "0")}. ` : ""}(${row.code})`;

/** One line of the table: the obligation of the server and what the user writes for it. */
function lineOf(row, change) {
  const line = { row };
  const box = (key, title, writable) => (writable ? el("input", {
    name: key, "aria-label": `${title} ${row.code}`, value: cents(row[key]) ? short(row[key]) : "", inputmode: "decimal", class: "cell low",
    // An amount that is typed is meant to be declared, as in the old program.
    oninput: (e) => { if (cents(typed(e.target.value))) line.taken.checked = true; change(); },
  }) : null);
  line.due = box("due_amount", "Datorat", true);
  line.deductible = box("deductible", "Deductibil", row.deducts);
  line.bonus = box("bonus", "Bonificație", row.reduces);
  line.taken = el("input", { type: "checkbox", checked: row.taken, "aria-label": `Preluat ${row.code}`, onchange: change });
  const name = `Scadență ${row.code}`;
  if (row.any_day) {
    line.box = field("", "due", row.due, { type: "date", "aria-label": name, onchange: change });
    line.day = line.box.querySelector("[name=due]");
  }
  else if (row.dues.length > 1) line.day = el("select", { "aria-label": name, onchange: change }, ...row.dues.map((day) => el("option", { value: day, selected: day === row.due }, roDate(day))));
  line.read = () => ({
    code: row.code, due_amount: typed(line.due.value), deductible: typed(line.deductible?.value ?? ""), bonus: typed(line.bonus?.value ?? ""), taken: line.taken.checked,
    due: line.day?.value || row.due, rate: row.rate,
  });
  line.filled = () => line.taken.checked || cents(typed(line.due.value)) > 0;
  return line;
}

export async function declaration100(content, month) {
  let lines = [];
  let table = el("div");
  let selected = null;
  let changed = false;
  const change = () => { changed = true; };
  const only = check("Numai cele completate", "filled", false, { onchange: () => draw() });
  const draw = () => {
    const shown = only.querySelector("input").checked ? lines.filter((l) => l.filled()) : lines;
    if (!shown.includes(selected)) selected = null;
    const next = grid([{ title: "Cod", show: (l) => label(l.row) }, { title: "Denumire creanță fiscală", show: (l) => l.row.name, tip: (l) => l.row.name },
      { title: "Datorat", num: true, show: (l) => l.due }, { title: "Deductibil", num: true, show: (l) => l.deductible ?? "" },
      ...(lines.some((l) => l.bonus) ? [{ title: "Bonificație", num: true, show: (l) => l.bonus ?? "" }] : []),
      { title: "Scadență", show: (l) => l.box ?? l.day ?? roDate(l.row.due) }, { title: "Preluat", show: (l) => l.taken },
      { title: "", show: (l) => (l.row.typed ? "modificat" : "") }, { title: "Cont bugetar", show: (l) => l.row.budget }], shown,
    { remember: (l) => { selected = l; }, selected: (l) => l === selected, rowClass: (l) => (l.row.taken ? "taken" : "") });
    table.replaceWith(next);
    table = next;
  };
  const load = async () => {
    const d = await book("GET", `/d100?month=${month}`);
    lines = d.rows.map((row) => lineOf(row, change));
    selected = null;
    changed = false;
    notes.replaceChildren(...d.notices.map((n) => el("p", { class: "bad" }, n)));
    draw();
  };
  const save = async () => {
    if (!changed) return;
    await book("PUT", "/d100", { month, rows: lines.filter((l) => l.filled() || l.row.typed).map((l) => l.read()) });
    await load();
  };
  const notes = el("div");
  const chosen = (work) => async () => {
    if (!selected) return say("Selectați o obligație", true);
    await work(selected);
  };
  content.append(el("p", { class: "note" }, `Declarația 100 pentru ${monthTitle(month)}. Sumele propuse sunt cele din contabilitate; le puteți schimba și puteți completa orice altă obligație. Declarantul este cel din Configurare salarii.`), notes,
    el("div", { class: "bar" },
      button("Actualizare date", async () => { await book("POST", "/d100/refresh", { month }); await load(); }),
      button("Încă o scadență", chosen(async (l) => {
        if (!l.row.repeats) return say("Numai accizele se declară de mai multe ori, cu scadențe diferite", true);
        const again = lineOf({ ...l.row, due_amount: "0.00", deductible: "0.00", taken: true, typed: true, due: `${month}-01` }, change);
        lines.splice(lines.indexOf(l) + 1, 0, again);
        selected = again;
        change();
        draw();
      })),
      button("_Șterg", chosen(async (l) => {
        if (!l.filled()) return say("Obligația nu are nimic completat");
        if (!(await ask(`Ștergeți sumele obligației ${l.row.code} din declarație?`))) return;
        // A second line of the same excise goes away; the first one stays in the list, empty.
        if (lines.filter((o) => o.row.code === l.row.code).length > 1) lines.splice(lines.indexOf(l), 1);
        else {
          for (const input of [l.due, l.deductible, l.bonus]) if (input) input.value = "";
          l.taken.checked = false;
        }
        changed = true;
        const kept = lines.filter((o) => o.filled()).map((o) => o.read());
        await book("PUT", "/d100", { month, rows: kept });
        await load();
      })),
      button("_Salvez", async () => { await save(); say("Declarația a fost salvată"); }), only, quickSearch(() => table)),
    table,
    el("div", { class: "bar" }, ...declarationButtons(async () => {
      await save();
      return made("/d100/xml", { month, rows: lines.map((l) => l.read()) });
    }, { class: "main", pdf: "Generare PDF 100", xml: false, form: async () => {
      await save();
      return ["/d100/form", { month, rows: lines.map((l) => l.read()) }];
    } }),
    button("OP-FV...", async () => {
      await save();
      await taxOrderWindow("100", month, lines.filter((l) => l.taken.checked).map((l) => {
        const o = l.read();
        // What is paid is what remains after the deductible part.
        return { code: String(o.code), due: o.due, amount: ((cents(o.due_amount) - cents(o.deductible) - cents(o.bonus)) / 100).toFixed(2) };
      }).filter((o) => cents(o.amount) > 0));
    }),
    button("Generare PDF 710", async () => {
      app.declarationTab = "d710";
      await open("declarations");
    })));
  await load();
}

export async function declaration710(content, given) {
  const when = field("Perioada corectată", "month", given, { type: "month" });
  const period = () => values(when.parentElement).month;
  const names = { due_initial: "Datorat declarat", due: "Datorat corect", deductible_initial: "Deductibil declarat", deductible: "Deductibil corect" };
  let lines = [];
  let table = el("div");
  const load = async () => {
    const { rows } = await book("GET", `/d100?month=${period()}`);
    // An excise with more due days stands once; its correction is for the usual one.
    lines = rows.filter((r, at) => rows.findIndex((o) => o.code === r.code) === at).sort((a, b) => a.position - b.position).map((row) => ({
      row, inputs: Object.fromEntries(Object.keys(names).filter((key) => row.deducts || !key.startsWith("deductible")).map((key) => [key, el("input", { "aria-label": `${key} ${row.code}`, inputmode: "decimal", class: "cell low" })])),
    }));
    const next = grid([{ title: "Cod", show: (l) => label(l.row) }, { title: "Obligație", show: (l) => l.row.name }, ...Object.entries(names).map(([key, title]) => ({ title, num: true, show: (l) => l.inputs[key] ?? "" }))], lines);
    table.replaceWith(next);
    table = next;
  };
  when.addEventListener("change", guarded(load));
  const corrected = () => ({
    month: period(),
    rows: lines.filter((l) => Object.values(l.inputs).some((i) => i.value)).map((l) => ({ code: l.row.code, rate: l.row.rate, ...Object.fromEntries(Object.entries(l.inputs).map(([key, input]) => [key, typed(input.value)])) })),
  });
  content.append(el("div", { class: "bar" }, when, quickSearch(() => table), ...declarationButtons(() => made("/d710/xml", corrected()),
    { class: "main", pdf: "Generare PDF 710", xml: false, form: () => ["/d710/form", corrected()] })), table);
  await load();
}
