// The printed VAT journal, how its VAT adds up and the way back to a document.
import { openSource } from "./records.js";
import { app, book, el, money, roDate } from "./ui.js";

/** Opens the screen where the document or the line of a journal row was entered. */
export async function openDocument(row) {
  if (row.date < app.from) app.from = row.date;
  if (row.date > app.to) app.to = row.date;
  // A row without a document is an entry on a VAT account: of cash, of bank or typed by hand.
  const source = row.document === null ? `/entry-source/${row.entry}` : `/document-source/${row.document}`;
  await openSource(await book("GET", source), row.date);
}

const bani = (text) => Math.round(Number(text ?? 0) * 100);
const lei = (value) => money((value / 100).toFixed(2));
const total = (rows, read) => rows.reduce((sum, r) => sum + bani(read(r)), 0);

const byReference = (rows) => [...new Set(rows.map((r) => r.reference))].sort((a, b) => (parseInt(a, 10) || 99) - (parseInt(b, 10) || 99));
// Cash VAT counts what was paid in the period; the rest counts the document.
const counted = (r) => r.paid ?? r;

/** How the deductible or collected VAT of the rows adds up, reference by reference. */
export function vatComputation(rows, from, purchases) {
  // An older document counts only through what is paid of it now.
  const figures = byReference(rows).map((reference) => [`Referința ${reference}`,
    total(rows.filter((r) => r.reference === reference && (r.paid || r.date >= from)), (r) => counted(r).vat)]);
  if (purchases) figures.push(["minus TVA nedeductibilă", -total(rows, (r) => r.nondeductible)]);
  const result = figures.reduce((sum, [, value]) => sum + value, 0);
  const line = (label, value, tag = "td") => el("tr", {}, el(tag, {}, label), el(tag, { class: "num" }, lei(value)));
  return el("table", {}, el("tbody", {}, ...figures.map(([label, value]) => line(label, value)),
    line(purchases ? "TVA deductibilă" : "TVA colectată", result, "th")));
}

/** The journal as it is printed: one line for each document and rate, then the sum of each
 * reference. */
export function journalSheet(rows, { title, company, from, to, party, names }) {
  const cash = rows.some((r) => r.paid);
  const paidHeads = cash ? ["Total plătit", "Bază exigibilă", "TVA exigibilă", "Bază neexigibilă", "TVA neexigibilă"] : [];
  const paidOf = (list) => (cash ? [(r) => r.paid?.total, (r) => r.paid?.base, (r) => r.paid?.vat, (r) => r.unpaid?.base, (r) => r.unpaid?.vat].map((read) => total(list, read)) : []);
  const amounts = (list) => [total(list, (r) => r.total), total(list, (r) => r.base), total(list, (r) => r.vat), ...paidOf(list)];
  const cells = (values) => values.map((v) => el("td", { class: "num" }, v ? lei(v) : ""));
  const table = (head, ...body) => el("table", { class: "printout" }, el("thead", {}, el("tr", {}, ...head.map((h) => el("th", {}, h)))), el("tbody", {}, ...body));
  const heads = ["Total document", "Bază impozitare", "Valoare TVA", ...paidHeads];
  const summed = (r) => [total([r], (x) => x.total), total([r], (x) => counted(x).base), total([r], (x) => counted(x).vat)];
  return el("article", {},
    el("h2", {}, title),
    el("p", {}, `${company.name}, cod fiscal ${company.tax_code}, perioada ${roDate(from)} – ${roDate(to)}`),
    table(["Nr. crt.", "Data", "Număr", party, "Cod fiscal", ...heads, "Referința"],
      ...rows.map((r, at) => el("tr", {},
        el("td", { class: "num" }, String(at + 1)), el("td", {}, roDate(r.date)), el("td", {}, r.number), el("td", {}, r.partner), el("td", {}, r.tax_code),
        ...cells(amounts([r])), el("td", {}, r.reference))),
      el("tr", { class: "total" }, el("td", { colspan: "5" }, "Total"), ...cells(amounts(rows)), el("td", {}))),
    el("h3", {}, "Total pe referințe"),
    table(["Referința", "Denumire", "Total", "Bază TVA", "TVA"],
      ...byReference(rows).map((reference) => {
        const mine = rows.filter((r) => r.reference === reference);
        return el("tr", {}, el("td", {}, reference), el("td", {}, names[reference] ?? ""),
          ...cells(mine.map(summed).reduce((all, row) => all.map((v, at) => v + row[at]), [0, 0, 0])));
      })),
    el("div", { class: "signers" }, ...["Întocmit", "Verificat"].map((who) => el("div", {}, el("p", {}, el("b", {}, who)), el("p", {}, "......................")))));
}
