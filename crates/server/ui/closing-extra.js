// What the pages of the month closing have beyond the calculation: the purchases that cannot
// be deducted, the bonus of OUG 153/2020, the fiscal register, declarations
// 107 and 177 and the values of declarations 392 and 700.
import { preview } from "./printing.js";
import { declarationButtons, formButton } from "./files.js";
import { made } from "./tax.js";
import { amount, app, ask, book, button, cents, el, field, grid, money, open, query, roDate, say, short, text, typed, values } from "./ui.js";

const figure = (label, name, value, props = {}) => field(label, name, cents(value) ? short(value) : "", { inputmode: "decimal", ...props });
const lei = (value) => typed(value ?? "");

/** Where the non-deductible amounts come from, and the rate proposed to a micro company. */
export async function taxNotes(content, locked, reload) {
  const { non_deductible: found, advice } = await book("GET", "/tax/extras");
  if (advice) {
    content.append(el("p", { class: "note advice" }, `Cota propusă: ${advice.percent}% (salariați: ${advice.employees}, venituri ${money(advice.income)} lei). ${advice.reason}`),
      ...(advice.warning ? [el("p", { class: "bad" }, advice.warning)] : []));
  }
  if (!found || (!cents(found.half) && !cents(found.full))) return;
  // As in the reference program the amounts are there without a question; each can be typed over in the table.
  const what = `50%: ${money(found.half)} lei, integral: ${money(found.full)} lei`;
  content.append(el("div", { class: "bar nondeductible" }, el("span", {}, `Cumpărări cu nedeductibilitate ${found.applied ? "completate în tabel" : "lăsate deoparte"} (${what}).`),
    button(found.applied ? "Le las deoparte" : "Le completez", async () => {
      await book("PUT", "/tax/nondeductible", { applied: !found.applied });
      await reload();
    }, { disabled: locked })));
}

/** `Registru...`: the printed calculation, every account with its turnover, then the tax. */
export async function printRegister(month) {
  const r = await book("GET", `/tax/register${query({ month })}`);
  const own = app.settings.vat === "none" ? "" : "RO";
  const head = ["Nr. crt.", "Cont", "Explicații privind operațiunile efectuate și calculul impozitului", "Rulaj", "Sumă nedeductibilă", "Sumă impozabilă"];
  const line = (cells, props = {}) => el("tr", props, ...cells.map((c, at) => el("td", { class: at > 2 || at === 0 ? "num" : "" }, String(c))));
  const sums = (b) => [money(b.turnover), money(b.excluded), money(b.taxable)];
  preview(r.title, () => [
    el("p", { class: "firm-line" }, `${app.firm.name}   c.f. ${own}${app.firm.tax_code}   r.c. ${app.firm.trade_register}`),
    el("h2", {}, r.title),
    el("div", { class: "period-line" }, el("span", {}, `${roDate(r.from)} - ${roDate(r.to)}`), el("span", {}, `${r.rate_label}: ${r.rate} %`)),
    el("table", { class: "register" }, el("thead", {}, el("tr", {}, ...head.map((h, at) => el("th", { class: at > 2 ? "num" : "" }, h)))),
      ...r.blocks.map((b) => el("tbody", {}, el("tr", {}, el("th", { colspan: 6 }, b.title)), ...b.rows.map((row) => line([row.number, row.account, row.name, ...sums(row)])), line(["", "", "Total:", ...sums(b)], { class: "whole" })))),
    el("div", { class: "figures" }, ...r.figures.map(([label, value, strong]) => el("p", { class: strong ? "strong" : "" }, el("span", {}, `${label}:`), el("span", {}, money(value))))),
    el("div", { class: "signs" }, ...["Întocmit", "Verificat"].map((who) => el("div", {}, who, el("div", { class: "sign" })))),
  ]);
}

/** OUG 153/2020: the typed equity, the percentage and the window of its formula. */
async function bonus(content, target, locked, month) {
  // It is computed while its December is being closed.
  if (month !== app.closing.month || !month.endsWith("-12") || month > "2025-12") return;
  const b = await book("GET", "/tax/bonus");
  const formula = el("div");
  const typedOr = (key) => (b.input[key] === null ? "" : short(b.input[key]));
  const form = el("form", { class: "form" },
    ...[["subscribed", "Capital social subscris"], ["equity", "Capital propriu contabil"], ["adjusted", "Capital propriu ajustat"]]
      .map(([key, label]) => field(`${label} (gol: ${money(b[key])})`, key, typedOr(key), { inputmode: "decimal" })),
    figure("Capital propriu ajustat, anul precedent", "previous", b.input.previous), figure("Capital propriu ajustat, 2020", "base_2020", b.input.base_2020));
  form.append(el("div", { class: "bar" },
    button("Calculez bonificația", async () => {
      const v = values(form);
      const optional = (value) => (value ? typed(value) : null);
      await book("PUT", "/tax/bonus", { subscribed: optional(v.subscribed), equity: optional(v.equity), adjusted: optional(v.adjusted), previous: lei(v.previous), base_2020: lei(v.base_2020) });
      await open("closing");
    }),
    button("Formula", () => formula.replaceChildren(el("div", { class: "printout" }, el("h3", {}, "Cum s-a stabilit procentul"), ...b.steps.map((s) => el("p", {}, s)),
      el("p", {}, `Procent total ${b.percent}% din impozitul anual de ${money(b.tax)} lei: ${money(b.value)} lei.`)))),
    button("Preiau în Valoare bonificație", () => {
      target().value = short(b.value);
      say("Apăsați Recalculez");
    }, { disabled: locked })));
  content.append(el("h2", {}, `Bonificație OUG 153/2020: ${b.percent}%, ${money(b.value)} lei`), form, formula);
}

/** The query of a year; without one the server takes the December that is being closed. */
const ofYear = (year) => (year ? query({ year }) : "");
const blankSponsor = () => ({ name: "", tax_code: "", address: "", amount: "0.00", reported: "0.00", deducted: "0.00" });
const whole = (value) => (cents(value) ? String(Math.round(Number(value))) : "");

/** Rows of inputs; `keys` are `[key, label, isMoney]`. */
function editor(keys, rows, blank) {
  const body = el("div", { class: "rows" });
  const add = (row) => {
    const line = el("div", { class: "bar row" }, ...keys.map(([key, label, isMoney, options]) => (options
      ? el("label", {}, label, el("select", { "data-line": key }, ...options.map(([v, t]) => el("option", { value: v, selected: String(row[key]) === v }, t))))
      : el("label", {}, label, el("input", { "data-line": key, value: isMoney ? whole(row[key]) : row[key] ?? "" })))), button("Elimin", () => line.remove()));
    body.append(line);
  };
  rows.forEach(add);
  return {
    node: el("div", {}, body, el("div", { class: "bar" }, button("Adaug rând", () => add(blank())))),
    read: () => [...body.querySelectorAll(".row")].map((line) => Object.fromEntries(keys.map(([key, , isMoney]) => {
      const value = line.querySelector(`[data-line="${key}"]`).value.trim();
      return [key, isMoney ? lei(value) : value];
    }))),
  };
}

export async function declaration107(slot, year = null) {
  const d = await book("GET", `/d107${ofYear(year)}`);
  const lines = editor([["name", "Beneficiar"], ["tax_code", "Cod fiscal"], ["address", "Adresa"], ["amount", "Sponsorizare", true], ["reported", "Suma reportată", true], ["deducted", "Suma dedusă", true]],
    d.lines, blankSponsor);
  const again = () => declaration107(slot, d.year);
  const save = async (rows) => { await book("PUT", "/d107", { year: d.year, lines: rows }); await again(); };
  slot.replaceChildren(el("h2", {}, `Declarația 107, anul ${d.year}`),
    el("p", { class: "note" }, d.typed ? "Rândurile sunt cele salvate de dvs." : "Rândurile sunt preluate din contabilitate."),
    ...(cents(d.unnamed) ? [el("p", { class: "bad" }, `Sponsorizări fără beneficiar în contabilitate: ${money(d.unnamed)} lei.`)] : []),
    lines.node, el("div", { class: "bar" },
      button("Salvez rândurile", async () => { await save(lines.read()); say("Salvat"); }),
      button("Preiau din contabilitate", () => save([]))));
}

const formOf = (kind, year) => declarationButtons(() => made(`/d${kind}/xml`, { year }), { label: `Generare XML ${kind}`, pdf: `Generare PDF ${kind}`, xml: false, form: () => [`/d${kind}/form`, { year }] });
/** The two declarations on sponsorships, beside that of the profit tax as in the reference program. */
export const yearForms = (year) => [...formOf("107", year), ...formOf("177", year)];

const redirectKinds = [["1", "1 Asociație, fundație sau cult"], ["2", "2 Alte sponsorizări"], ["3", "3 Mecenat"], ["4", "4 Burse private"], ["5", "5 Organizație internațională"]];

export async function declaration177(slot, year = null) {
  const d = await book("GET", `/d177${ofYear(year)}`);
  const form = el("form", { class: "form" }, figure("Redirecționat prin cereri anterioare", "previous", d.request.previous));
  const lines = editor([["kind", "Tip", false, redirectKinds], ["tax_code", "Cod fiscal"], ["name", "Beneficiar"], ["address", "Adresa"], ["contract", "Contract (număr / data)"], ["iban", "IBAN"], ["amount", "Suma", true]],
    d.request.beneficiaries, () => ({ kind: 1, tax_code: "", name: "", address: "", contract: "", iban: "", amount: "0.00" }));
  slot.replaceChildren(el("h2", {}, `Declarația 177, anul ${d.year}`),
    el("p", { class: "note" }, `Plafon ${money(d.maximum)} lei, folosit în contabilitate ${money(d.used)} lei, rămas de redirecționat ${money(d.remaining)} lei.`),
    form, lines.node, el("div", { class: "bar" },
      button("Salvez cererea", async () => {
        await book("PUT", "/d177", { year: d.year, previous: lei(values(form).previous), beneficiaries: lines.read().map((l) => ({ ...l, kind: Number(l.kind) })) });
        await declaration177(slot, d.year);
        say("Salvat");
      })));
}

/** The bonus and the two sponsorship declarations, under the tax figures. */
export async function taxTools(content, target, locked, month) {
  const slot = el("div", { class: "sponsorships" });
  const year = Number(month.slice(0, 4));
  if (month.endsWith("-12")) content.append(el("div", { class: "bar" }, ...yearForms(year), button("Date pentru 107", () => declaration107(slot, year)), button("Date pentru 177", () => declaration177(slot, year))));
  content.append(slot);
  await bonus(content, target, locked, month);
}

/** The page `Declarația 392/700`, open in December only. */
export async function yearPage(content, year) {
  const data = await book("GET", `/tax/yearly${ofYear(year)}`);
  const again = () => open("closing");
  const form = el("form", { class: "form year-values" }, ...["392", "700"].map((section) => el("fieldset", {}, el("legend", {}, section === "392" ? `Declarația ${data.form}` : "Declarația 700"),
    ...data.fields.filter((f) => f.section === section).map((f) => el("div", {}, field(f.label, f.key, f.value),
      el("small", { class: "bad" }, f.guidance), el("small", { class: "note" }, ` Sursa: ${f.source}.${f.value === f.computed ? "" : ` Calculat: ${f.computed || "-"}.`}`))))));
  content.append(el("p", { class: "note" }, `Anul ${data.year}. Valorile modificate se folosesc direct, fără o nouă actualizare.`),
    ...data.notices.map((n) => el("p", { class: "bad" }, n)),
    el("div", { class: "bar" }, button("Actualizare date", async () => { await book("POST", "/tax/yearly/refresh", { year }); await again(); say("Datele au fost preluate"); }),
      ...declarationButtons(() => book("GET", `/tax/yearly/xml${ofYear(year)}`), { label: `Generare XML ${data.form}`, pdf: `Generare PDF ${data.form.slice(0, 3)}`, xml: false, form: () => ["/tax/yearly/form", { year }] }),
      ...formButton("Generare PDF 700", async () => {
        if (app.settings.vat !== "quarterly" && !(await ask("Declarația 700 din acest ecran se depune numai de plătitorii de TVA trimestrial. Sunteți sigur că doriți să continuați?"))) return null;
        return ["/tax/yearly/form-700", { year }];
      }),
      button("Salvez valorile", async () => { await book("PUT", "/tax/yearly", { year, values: values(form) }); await again(); say("Salvat"); })),
    form);
}

/** `Sume din facturi` that the accounts of deferred VAT no longer hold. */
export const adjustmentTable = (rows) => grid([text("Cont", "account"), amount("Sold cont", (r) => r.balance), amount("Din facturile neîncasate / neplătite", (r) => r.expected),
  text("Debit", "debit"), text("Credit", "credit"), amount("Reglare", (r) => r.amount)], rows);
