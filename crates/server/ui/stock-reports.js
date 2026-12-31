// The production report and the longer printouts of the stock reports.
import { panel } from "./common.js";
import { docHead, page, signatures } from "./goods.js";
import { printSheet, sum, table } from "./panel.js";
import { preview } from "./printing.js";
import { spanOf } from "./report.js";
import { openOperation } from "./stock.js";
import { reportTools } from "./stock-tools.js";
import { app, book, button, check, date, decimal, el, field, grid, money, query, quickSearch, roDate, say, short, show, text, values } from "./ui.js";

const quantity = (title, key) => ({ title, num: true, show: (r) => short(r[key], 3), sort: (r) => Number(r[key]) });
const value = (title, key) => ({ title, num: true, show: (r) => money(r[key]), sort: (r) => Number(r[key]), total: (rows) => money(sum(rows, (r) => r[key])) });
const interval = (span) => `Perioada ${roDate(span.from)} - ${roDate(span.to)}`;

export async function productionReport(root) {
  const span = spanOf(root);
  const all = await book("GET", `/stock/reports/production${query(span)}`);
  const tools = reportTools(root, all, "production", "Situație producție");
  const made = tools.rows.filter((r) => r.kind === "Produs");
  // The lists narrow the products; what is consumed for them comes along from any warehouse.
  // Consumption whose product is not handed over yet stands for itself.
  const shown = new Set(made.map((r) => r.document));
  const products_ = new Set(all.filter((r) => r.kind === "Produs").map((r) => r.document));
  const used = [...all.filter((r) => r.kind === "Consum" && shown.has(r.document)), ...tools.rows.filter((r) => r.kind === "Consum" && !products_.has(r.document))];
  const consumption = (document) => used.filter((r) => r.document === document);
  const rows = made.map((r) => ({ ...r, consumed: sum(consumption(r.document), (c) => c.value) }));
  let chosen = null;
  const below = el("div");
  const columns = [date("Data", "date"), text("Document", "number"), text("Tip", "item_type"), text("Denumire articol", "name"), text("Cod", "code"), text("UM", "unit"),
    text("Gestiune", "warehouse"), ...(app.options.lot_tracking ? [text("Lot", "lot")] : []), quantity("Cantitate", "quantity"), decimal("Preț prestabilit", "price", 4), value("Valoare", "value"),
    ...(all.some((r) => r.order) ? [text("Comandă", "order")] : [])];
  // What was consumed, one line for each article and warehouse, as the reference program cumulates it.
  const together = (lines) => {
    const found = new Map();
    for (const l of lines) {
      const key = `${l.code}\t${l.warehouse}`;
      const same = found.get(key) ?? { ...l, quantity: 0, value: 0 };
      same.quantity += Number(l.quantity);
      same.value += Math.round(Number(l.value) * 100);
      found.set(key, same);
    }
    return [...found.values()].map((l) => ({ ...l, quantity: l.quantity.toFixed(3), value: (l.value / 100).toFixed(2), price: l.quantity ? (l.value / 100 / l.quantity).toFixed(4) : "0.0000" }));
  };
  const lower = [text("Tip", "item_type"), text("Denumire articol", "name"), text("Cod", "code"), text("UM", "unit"), text("Gestiune descărcare", "warehouse"),
    quantity("Cantitate", "quantity"), decimal("Preț unitar", "price", 2), value("Valoare", "value")];
  const consumed = () => {
    const only = app.consumptionOfProduct && chosen;
    const lines = together(only ? consumption(chosen.document) : used);
    below.replaceChildren(el("h2", {}, only ? `Consumurile bonului ${chosen.number} din ${roDate(chosen.date)}` : "Toate consumurile"), grid(lower, lines, { total: lines }));
  };
  const products = grid([...columns, value("Consum", "consumed")], rows, {
    total: rows,
    rowClass: (r) => (r.validated ? "" : "draft"),
    onselect: (r) => {
      chosen = r;
      tools.select(r);
      consumed();
    },
  });
  consumed();
  const selectedOnly = check("Afișează numai consumurile aferente produsului selectat", "only", app.consumptionOfProduct ?? false,
    { onchange: (e) => { app.consumptionOfProduct = e.target.checked; consumed(); } });

  const price4 = (r) => money(Number(r.price).toFixed(4));
  const total = (lines) => money(sum(lines, (r) => r.value));
  const bold = (label, lines) => el("p", {}, el("b", {}, `${label}: ${total(lines)}`));
  const head = (title) => docHead(title, "", "", [interval(span), ...tools.chosen]);
  // The products of each warehouse with their total, and the whole total.
  const handed = () => {
    const titles = ["Data", "Nr. doc.", "Denumire", "Cod", "UM", "Cantitate", "Preț", "Valoare"];
    const places = [...new Set(rows.map((r) => r.warehouse))].sort((a, b) => a.localeCompare(b, "ro"));
    const last = (label, lines) => ["", "", label, "", "", "", "", total(lines)];
    printSheet(page(...head("Situația producției"), ...places.flatMap((place) => {
      const lines = rows.filter((r) => r.warehouse === place);
      return [el("h2", {}, `Gestiunea: ${place}`),
        table(titles, [...lines.map((r) => [roDate(r.date), r.number, r.name, r.code, r.unit, short(r.quantity), price4(r), money(r.value)]), last("Total pe gestiune", lines)])];
    }), table(titles, [last("Total general", rows)])));
  };
  const usedTable = (lines) => table(["Gestiune descărcare", "Denumire", "Cod", "UM", "Cantitate", "Preț", "Valoare"],
    lines.map((l) => [l.warehouse, l.name, l.code, l.unit, short(l.quantity), price4(l), money(l.value)]));
  // One list of all the notes, each with its product and what it consumed.
  const listed = (title, blocks, lines) => printSheet(page(...head(title), ...blocks,
    bold("Total general consumuri", lines), bold("Total general produse", rows), signatures([["Predător"], ["Primitor"]])));
  const ofShown = used.filter((l) => shown.has(l.document));
  const withConsumption = () => listed("Situația bonurilor de predare cu consumuri", rows.map((r) => {
    const lines = consumption(r.document);
    return el("section", { class: "group" }, table(["Nr. int.", "Data", "Gestiune", "Produs", "Cod", "UM", "Cantitate", "Preț", "Valoare"],
      [[r.number, roDate(r.date), r.warehouse, r.name, r.code, r.unit, short(r.quantity), price4(r), money(r.value)]]),
    el("h2", {}, "Consumuri"), usedTable(lines), bold("Total consumuri", lines), bold("Total produse", [r]));
  }), ofShown);
  // Each product once for each warehouse, with everything that all its notes consumed.
  const cumulated = () => listed("Situația bonurilor de predare cu consumuri, cumulată", together(rows).map((product) => {
    const documents = rows.filter((r) => r.code === product.code && r.warehouse === product.warehouse).map((r) => r.document);
    const lines = together(used.filter((u) => documents.includes(u.document)));
    return el("section", { class: "group" }, table(["Produs", "Cod", "Gestiune", "UM", "Cantitate", "Preț", "Valoare"],
      [[product.name, product.code, product.warehouse, product.unit, short(product.quantity), price4(product), money(product.value)]]),
    el("h2", {}, "Consumuri"), usedTable(lines), bold("Total consumuri", lines), bold("Total produse", [product]));
  }), ofShown);

  show(root, "Situație producție",
    tools.period(button("_Tipărire", handed), quickSearch(() => products)),
    tools.bar,
    el("div", { class: "bar" }, button("Predări cu consumuri", withConsumption), button("Cumulat cu consumuri", cumulated),
      button("Deschide operația", () => (chosen ? openOperation(chosen.screen, chosen.document, chosen.date) : say("Selectați un produs", true)))),
    products, selectedOnly, below);
}

/**
 * A printout under the title and the first signature that the user types, as the reference program asks for
 * them. `pages` makes it from the two.
 */
function titled(usual, signer, pages) {
  const form = el("form", { class: "form" }, field("Titlu", "title", usual), field("Prima semnătură", "signer", signer));
  const made = () => {
    const v = values(form);
    return pages(v.title || usual, v.signer);
  };
  form.addEventListener("submit", (e) => e.preventDefault());
  const dialog = panel("Tipărire", form, el("div", { class: "bar" },
    button("Tipăresc", () => { const chosen = made(); dialog.close(); printSheet(...chosen); }, { class: "main" }),
    button("Previzualizare", () => { const chosen = made(); dialog.close(); preview(usual, () => chosen.map((p) => p.cloneNode(true))); }),
    button("Renunț", () => dialog.close())));
}

const pieces = (text) => (Number(text) ? short(text, 3) : "");
const worth = (text) => (Number(text) ? money(text) : "");

/** The ledger of one article: what came, what went and what stayed after each operation. */
function cardPage(title, item, place, card, span) {
  // With all warehouses together, each line says where it happened.
  const where = (cell) => (place ? [] : [cell]);
  const count = (key) => short(card.lines.reduce((s, l) => s + Number(l[key]), 0).toFixed(3), 3);
  return [
    ...docHead(title, "", "", [interval(span), `Gestiunea: ${place || "Toate gestiunile"}`, `${item.code} ${item.name} (${item.unit})`,
      `Stoc inițial: ${short(card.initial, 3)} | Sold inițial: ${money(card.initial_value)}`]),
    table(["Data", "Nr. doc.", ...where("Gestiune"), "Intrări", "Ieșiri", "Stoc", "Val. intrări", "Val. ieșiri", "Preț", "Explicație"],
      [...card.lines.map((l) => [roDate(l.date), l.number, ...where(l.warehouse), pieces(l.received), pieces(l.issued), short(l.left, 3),
        worth(l.received_value), worth(l.issued_value), money(Number(l.price).toFixed(4)), l.explanation]),
      ["", "Total", ...where(""), count("received"), count("issued"), "", money(sum(card.lines, (l) => l.received_value)), money(sum(card.lines, (l) => l.issued_value)), "", ""]]),
    el("p", {}, `Stoc final: ${short(card.left, 3)} | Sold final: ${money(card.left_value)}`),
  ];
}

export function printCard(item, place, card, span) {
  titled("Fișa de magazie", "", (title, signer) => [page(cardPage(title, item, place, card, span), signer ? signatures([[signer]]) : null)]);
}

/** The ledgers of the articles that moved in the period, by name, one after the other, as the reference program. */
export async function printCards(items, wanted, place, span) {
  const cards = [];
  for (const item of [...items].sort((a, b) => a.name.localeCompare(b.name, "ro"))) {
    const card = await book("GET", `/stock/card${query(wanted(item.id))}`);
    if (card.lines.length) cards.push(el("section", {}, ...cardPage("Fișa de magazie", item, place, card, span)));
  }
  if (!cards.length) return say("Nu există articole cu mișcări în perioadă", true);
  printSheet(page(...cards));
}

/**
 * The management report: a block for each day with movements, with its balances. `perDay`
 * puts each day on a page of its own; otherwise they follow each other and the turnover of
 * the period closes the report.
 */
export function managementPrints(report, warehouse, span, perDay) {
  let balance = Math.round(Number(report.opening) * 100);
  const days = [...new Set(report.lines.map((l) => l.date))].map((day) => {
    const rows = report.lines.filter((l) => l.date === day);
    const opening = balance;
    for (const l of rows) balance += Math.round(Number(l.received) * 100) - Math.round(Number(l.issued) * 100);
    return [
      el("h2", {}, `Data: ${roDate(day)}`), el("p", {}, `Sold inițial: ${money((opening / 100).toFixed(2))}`),
      table(["Explicație", "Număr intern", "Valoare intrări", "Valoare ieșiri"],
        [...rows.map((l) => [l.explanation, l.number, worth(l.received), worth(l.issued)]),
          ["Total", "", money(sum(rows, (l) => l.received)), money(sum(rows, (l) => l.issued))]]),
      el("p", {}, `Sold final: ${money((balance / 100).toFixed(2))}`),
    ];
  });
  const head = (title, ...lines) => docHead(title, "", "", [`Gestiunea: ${warehouse}`, ...lines]);
  const foot = (signer) => signatures([[signer], ["Contabilitate"]]);
  if (perDay) {
    if (!days.length) return say("Nu există mișcări în perioadă", true);
    return printSheet(...days.map((day) => page(head("Raport de gestiune"), day, foot("Gestionar"))));
  }
  titled("Raport de gestiune", "Gestionar", (title, signer) => [page(head(title, interval(span), `Sold inițial: ${money(report.opening)}`), ...days,
    el("p", {}, el("b", {}, `Total general rulaje: intrări ${money(report.received)}, ieșiri ${money(report.issued)}`)),
    el("p", {}, `Sold final: ${money(report.closing)}`), foot(signer || "Gestionar"))]);
}
