// Declaration 101: the rows with their formulas, as a page of the month closing and of the
// yearly declarations.
import { declaration107, declaration177, yearForms } from "./closing-extra.js";
import { declarationButtons } from "./files.js";
import { taxOrderWindow } from "./tax-orders.js";
import { made } from "./tax.js";
import { ask, book, button, cents, check, choice, el, grid, guarded, money, query, quickSearch, roDate, say, short, typed } from "./ui.js";

const whole = (value) => (cents(value) ? short(value) : "");

/** The window of a formula: what it is, how it is written and the way back to the standard one. */
function formulaWindow(row, again) {
  const text = el("textarea", { name: "formula", rows: "6", cols: "60", readonly: row.computed, "aria-label": `Formula rândului ${row.number}` }, row.formula);
  const wrong = el("p", { class: "bad" });
  const close = () => dialog.remove();
  const keep = (formula) => async () => {
    try {
      await book("PUT", "/d101/formula", { key: row.key, formula });
    } catch (error) {
      wrong.textContent = error.message;
      return;
    }
    close();
    await again();
  };
  const dialog = el("dialog", { class: "panel formula", onclose: close }, el("h2", {}, `Formula rândului ${row.number}: ${row.label}`), text, wrong,
    el("p", { class: "note" }, row.computed ? "Rândul se calculează din celelalte și nu se schimbă."
      : "(cont, d) și (cont, c): rulajul anului, debitor sau creditor, al contului cu analiticele lui; la conturile din clasele 1-5, soldul final. (cont, n): suma nedeductibilă sau neimpozabilă din calculul impozitului. "
        + "rd.13: alt rând. Se pot scrie și sume. În paranteze drepte: [rezerva legala], [pierdere], [sponsorizare], [suma dedusa], [bonificatie], [declaratia 100], [venituri adaugate], [cheltuieli adaugate]."),
    el("div", { class: "bar" }, ...(row.computed ? [] : [button("_Salvez", () => keep(text.value)(), { class: "main" }), button("Formula standard", keep(""), { disabled: !row.changed })]), button("Închid", close)));
  document.body.append(dialog);
  dialog.showModal();
}

/** Fills `content`. `year` is empty for the year that the books propose. */
export async function declaration101(content, year = null) {
  const d = await book("GET", `/d101${year ? query({ year }) : ""}`);
  const again = () => declaration101(content, d.year);
  const inputs = new Map(d.rows.filter((r) => !r.computed).map((r) => [r.key, el("input", { class: r.typed ? "cell typed" : "cell", value: whole(r.value), "aria-label": `${r.number} ${r.label}`, inputmode: "decimal" })]));
  const save = async () => {
    const values = Object.fromEntries(d.rows.filter((r) => inputs.has(r.key) && (r.typed || inputs.get(r.key).value !== whole(r.value))).map((r) => [r.key, typed(inputs.get(r.key).value)]));
    await book("PUT", "/d101", { year: d.year, values });
  };
  const rectifying = check("Declarație rectificativă", "rectifying");
  const payer = choice("Tip", "payer", d.payers.map(([code, label]) => [String(code), `(${code}) ${label}`]), String(d.payer));
  payer.addEventListener("change", guarded(async (e) => {
    await book("PUT", "/d101/payer", { payer: Number(e.target.value) });
    await again();
  }));
  const papers = el("div", { class: "sponsorships" });
  const started = Number(d.from.slice(5, 7));
  const table = grid([{ title: "Denumire indicatori", show: (r) => r.label }, { title: "Nr.", num: true, show: (r) => r.number }, { title: "Sume", num: true, show: (r) => inputs.get(r.key) ?? money(r.value).replace(".00", "") },
    { title: "Formula", show: (r) => button("...", () => formulaWindow(r, again), { title: r.formula || "fără formulă", "aria-label": `Formula ${r.number}` }) },
    { title: "", show: (r) => [r.typed ? "sumă scrisă" : "", r.changed ? "formulă schimbată" : ""].filter(Boolean).join(", ") }], d.rows, { rowClass: (r) => (r.computed ? "whole" : "") });
  content.replaceChildren(el("p", { class: "note" }, `Anul ${d.year}, de la ${roDate(d.from)} la ${roDate(d.to)}. Scadență: ${roDate(d.due)}.${started > 1 ? ` Societatea a trecut de la impozitul micro la cel pe profit în trimestrul ${(started + 2) / 3}.` : ""}`),
    el("div", {}, ...d.warnings.map((w) => el("p", { class: "bad" }, w))),
    el("div", { class: "bar" }, rectifying, payer, button("Actualizare formule", async () => { await book("POST", "/d101/formulas/reset", {}); await again(); say("Formulele sunt cele standard"); }),
      button("Actualizare date", async () => {
        const own = d.rows.some((r) => r.typed);
        if (own && !(await ask("Se renunță la sumele scrise de dvs. și se preiau cele din contabilitate. Continuați?"))) return;
        await book("PUT", "/d101", { year: d.year, values: {} });
        await again();
        say("Verificați sumele și completați rândurile pe care programul nu le poate prelua");
      }),
      button("Recalculez", async () => { await save(); await again(); }, { class: "main" }), quickSearch(() => table)),
    table,
    el("div", { class: "bar" }, ...declarationButtons(async () => {
      await save();
      return made("/d101/xml", { year: d.year, rectifying: rectifying.querySelector("input").checked });
    }, { pdf: "Generare PDF 101", xml: false, form: async () => {
      await save();
      return ["/d101/form", { year: d.year, rectifying: rectifying.querySelector("input").checked }];
    } }),
    ...yearForms(d.year),
    button("OP-FV...", async () => { await save(); await taxOrderWindow("101", `${d.year}-12`); }, { disabled: !d.rows.some((r) => r.key === "P52" && cents(r.value) > 0), title: "Ordinul de plată pentru diferența de impozit, rândul 52" }),
    button("Date pentru 107", () => declaration107(papers, d.year)), button("Date pentru 177", () => declaration177(papers, d.year)), button("Tipărire", () => print())), papers);
}
