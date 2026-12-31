// Stock features besides the documents: spreadsheets, the printed documents with what
// OMFP 2634/2015 (annex 1, points 2 and 3) asks for, lots and projects of lines, offer
// lists, the code lists and barcode scanning.
import { api } from "./auth.js";
import { fileField } from "./file-field.js";
import { lotsText } from "./lots.js";
import { panel, printSheet, small, sum, tabBar, table, tickBox } from "./panel.js";
import { pastedRows } from "./serials.js";
import { app, book, button, call, check, choice, el, field, guarded, idOrNull, lookup, money, open, picture, query, refresh, roDate, saveFile, say, short, values, newDate } from "./ui.js";

const base = () => `/api/companies/${app.firm.code}`;

const upload = (path, file, params = {}) => api("POST", `${base()}${path}${query({ file: file.name, ...params })}`, file);

/* Printed documents */

/** Who issues the document, then its name, number and date and the parties. */
export function docHead(title, number, date, lines = []) {
  const f = app.firm;
  const who = [f.tax_code && `cod fiscal ${f.tax_code}`, f.trade_register, [f.address, f.city, f.county].filter(Boolean).join(", "), f.share_capital && `capital social ${f.share_capital}`];
  return [
    el("p", { class: "issuer" }, el("b", {}, f.name), ` ${who.filter(Boolean).join(" | ")}`),
    el("h1", {}, [title, number && `nr. ${number}`, date && `din ${roDate(date)}`].filter(Boolean).join(" ")),
    ...lines.filter(Boolean).map((line) => el("p", {}, line)),
  ];
}

/** A column for each person who answers for the operation: role, name and signature. */
export const signatures = (roles) => el("div", { class: "signers" }, ...roles.map(([role, name]) =>
  el("div", {}, el("p", {}, el("b", {}, role)), el("p", {}, `Nume și prenume: ${name || "......................"}`), el("p", {}, "Semnătura: ......................"))));

export const page = (...content) => el("section", { class: "page" }, ...content.flat().filter(Boolean));

/** Puts the pages on the print sheet. */
export const printPages = (pages) => printSheet(...pages.map((content) => page(content)));

const documentTitles = {
  opening: "Lista stocurilor inițiale", transfer: "Notă de transfer (bon de predare, transfer, restituire)", consumption: "Bon de consum",
  production: "Bon de predare / primire", count: "Listă de inventariere", use: "Proces verbal de dare în folosință", scrap: "Proces verbal de scoatere din uz",
  disassembly: "Proces verbal de dezmembrare", special: "Proces verbal de operații speciale cu stocuri", price: "Proces verbal de schimbare a prețului",
  adjustment: "Notă de reglare a descărcării",
};

const roles = (kind, keeper, target, employee) => ({
  transfer: [["Predător (gestionar)", keeper], ["Primitor (gestionar)", target]],
  consumption: [["Șef compartiment"], ["Gestionar", keeper], ["Primitor"]],
  production: [["Predător"], ["Primitor (gestionar)", keeper], ["Verificat"]],
  count: [["Comisia de inventariere"], ["Gestionar", keeper], ["Contabilitate"]],
  use: [["Aprobat"], ["Gestionar", keeper], ["Primitor", employee]],
  scrap: [["Comisia de declasare"], ["Gestionar", keeper], ["Aprobat"]],
  price: [["Comisia"], ["Gestionar", keeper], ["Aprobat"]],
  disassembly: [["Gestionar", keeper], ["Primitor"]],
  special: [["Gestionar", keeper]],
})[kind] ?? [["Întocmit"], ["Gestionar", keeper], ["Aprobat"]];

const total = (lines) => money(sum(lines, (l) => l.value));
const price2 = (text) => money(short(text, 2));
const price4 = (text) => money(Number(text).toFixed(4));

/** The table of the lines of one kind of document. */
function lineTable(data, items, blank) {
  const { kind, lines, choices = {} } = data;
  const lot = (l) => lotsText(choices[l.id]);
  const lots = Object.values(choices).some(lotsText);
  const listed = (l) => (Number(l.price) ? l.price : l.listed ?? "0.0000");
  if (kind === "count" && blank) {
    return table(["Nr.", "Cod", "Denumire", "UM", "Stoc scriptic", "Stoc faptic", "Diferențe", "Preț", "Observații"],
      lines.map((l, i) => [i + 1, l.code, l.name, l.unit, l.book === null ? "" : short(l.book), "", "", price2(listed(l)), ""]));
  }
  if (kind === "count") {
    const difference = (l) => (l.book === null ? 0 : Number(l.quantity) - Number(l.book));
    // The value of the books and of what was counted, at the price of the line.
    const worth = (quantity, l) => (Math.round(Number(quantity ?? 0) * Number(listed(l)) * 100) / 100).toFixed(2);
    return table(["Nr.", "Cod", "Denumire", "UM", "Stoc scriptic", "Stoc faptic", "Plus", "Minus", "Preț", "Valoare scriptică", "Valoare faptică", "Valoare diferențe", "Cauze"],
      [...lines.map((l, i) => [i + 1, l.code, l.name + (lot(l) ? ` (lot ${lot(l)})` : ""), l.unit, l.book === null ? "" : short(l.book), short(l.quantity),
        difference(l) > 0 ? short(difference(l).toFixed(3)) : "", difference(l) < 0 ? short((-difference(l)).toFixed(3)) : "",
        price2(listed(l)), money(worth(l.book, l)), money(worth(l.quantity, l)), money(l.value), ""]),
      ["", "", "Total general", "", "", "", "", "", "", money(sum(lines, (l) => worth(l.book, l))), money(sum(lines, (l) => worth(l.quantity, l))), total(lines), ""]]);
  }
  if (kind === "price") {
    const change = (l) => (Number(l.price) - Number(l.previous ?? 0)).toFixed(4);
    return table(["Cod", "Denumire", "UM", "Stoc", "Preț vechi", "Preț nou", "Diferență preț", "Diferență valoare"],
      [...lines.map((l) => [l.code, l.name, l.unit, l.book === null ? "" : short(l.book), price2(l.previous ?? "0.0000"), price2(l.price), price2(change(l)), money(l.value)]),
        ["", "Total", "", "", "", "", "", total(lines)]]);
  }
  if (kind === "special") {
    const part = (title, rows) => (rows.length ? [el("h2", {}, title), table(["Nr.", "Cod", "Denumire", "UM", "Cantitate", "Preț unitar", "Valoare"],
      [...rows.map((l, i) => [i + 1, l.code, l.name, l.unit, short(l.quantity.replace("-", "")), price2(l.price), money(l.value.replace("-", ""))]),
        ["", "", "Total", "", "", "", money(sum(rows, (l) => Math.abs(Number(l.value))))]])] : []);
    return el("div", {}, ...part("Încărcare cantitate", lines.filter((l) => Number(l.quantity) > 0)), ...part("Descărcare cantitate", lines.filter((l) => Number(l.quantity) < 0)));
  }
  if (data.places) {
    return table(["Nr.", "Gestiune", "Cod", "Denumire", "UM", "Cantitate", "Preț unitar", "Valoare"],
      [...lines.map((l, i) => [i + 1, data.places[i], l.code, l.name, l.unit, short(l.quantity), price4(l.price), money(l.value)]),
        ["", "", "", kind === "production" ? "Total consumuri" : "Total încărcări", "", "", "", total(lines)]]);
  }
  // A transfer names the article that arrives, when it is another one.
  const others = kind === "transfer" || lines.some((l) => l.target);
  const received = (l) => {
    const item = items.find((i) => i.id === l.target);
    return [item?.code ?? "", item?.name ?? ""];
  };
  // Vouchers of consumption and of inventory objects name the type of each article and price
  // it to four decimals.
  const typed = ["consumption", "use", "scrap"].includes(kind);
  const type = (cell) => (typed ? [cell] : []);
  const head = ["Nr.", "Cod", "Denumire", "UM", ...type("Tip"), ...(lots ? ["Lot"] : []), "Cantitate", "Preț unitar", "Valoare", ...(others ? ["Cod destinație", "Denumire destinație"] : [])];
  return table(head, [...lines.map((l, i) => [i + 1, l.code, l.name, l.unit, ...type(l.kind_name), ...(lots ? [lot(l)] : []), short(l.quantity), typed ? price4(l.price) : price2(l.price), money(l.value),
    ...(others ? received(l) : [])]),
  ["", "", "Total", "", ...type(""), ...(lots ? [""] : []), "", "", total(lines), ...(others ? ["", ""] : [])]]);
}

/** A stock document with what its pages need. */
export async function loadDocument(id) {
  const [data, goods] = await Promise.all([book("GET", `/stock-documents/${id}`), book("GET", `/stock-documents/${id}/goods`)]);
  let employee = "";
  if (["use", "scrap"].includes(data.document.kind)) {
    const [chosen, people] = await Promise.all([book("GET", `/stock-documents/${id}/employee`), book("GET", "/employee-names")]);
    employee = people.find((p) => p.id === chosen.employee)?.name ?? "";
  }
  return { ...data.document, lines: data.lines, choices: goods.choices, costs: goods.production.costs, order: goods.production.order, employee };
}

/** The product of a production or of a disassembly, as a table of one row. */
function productTable(data, items) {
  const item = items.find((i) => i.id === data.item);
  // A dismantled article has the price of what left the stock.
  const unit = data.kind === "disassembly" && Number(data.quantity) ? (Number(data.value) / Number(data.quantity)).toFixed(4) : data.price;
  return table(["Cod", "Produs", "UM", "Cantitate", "Preț", "Valoare"], [[item?.code, item?.name, item?.unit, short(data.quantity), price4(unit), money(data.value)]]);
}

/**
 * The content of one stock document. `options`: `title`, `blank` (a counting list),
 * `onlyProduct`, `onlyLines`, `parties` (extra lines), `roles`.
 */
export function documentContent(data, context, options = {}) {
  const place = (id) => context.warehouses.find((w) => w.id === id);
  const from = place(data.warehouse);
  const to = place(data.target);
  const parties = [
    from && `Gestiunea${to ? " predătoare" : ""}: ${from.name}`,
    to && `Gestiunea primitoare: ${to.name}`,
    data.employee && `Salariat: ${data.employee}`,
    data.order && `Comanda de producție: ${data.order}`,
    data.notes && `Explicații: ${data.notes}`,
    ...(options.parties ?? []),
  ];
  const product = data.item && !options.onlyLines ? productTable(data, context.items) : null;
  // Where each load went or each consumption came from, as a column of its own.
  const placed = ["disassembly", "production"].includes(data.kind);
  const lines = placed ? { ...data, places: data.lines.map((l) => place(l.warehouse ?? data.warehouse)?.name ?? "") } : data;
  const costs = data.costs?.length && !options.onlyProduct
    ? [el("h2", {}, "Alte cheltuieli"), table(["Data", "Denumire", "Valoare"], data.costs.map((c) => [roDate(c.date), c.name, money(c.value)]))] : [];
  const way = data.kind === "special" ? [...new Set(data.lines.map((l) => (Number(l.quantity) > 0 ? "Încărcare cantitate" : "Descărcare cantitate")))] : [];
  return [
    ...docHead(options.title ?? (way.length === 1 ? way[0] : documentTitles[data.kind]), data.number, data.date, parties),
    product,
    options.onlyProduct ? null : lineTable(lines, context.items, options.blank),
    placed && !options.onlyLines ? el("p", {}, el("b", {}, `Total produse: ${money(data.value)}`)) : null,
    ...costs,
    signatures(options.roles ?? roles(data.kind, from?.keeper, to?.keeper, data.employee)),
  ];
}

/**
 * The productions of one day on one paper: each with its own price and, if asked, with what
 * it consumed; the totals of the day close it.
 */
export function producedDay(documents, context, withConsumption, options = {}) {
  const [first] = documents;
  const spent = money(sum(documents.flatMap((d) => d.lines), (l) => l.value));
  const made = money(sum(documents, (d) => d.value));
  const product = (d) => {
    const item = context.items.find((i) => i.id === d.item);
    return [d.number, item?.code, item?.name, item?.unit, short(d.quantity), price4(d.price), money(d.value)];
  };
  const head = ["Nr. int.", "Cod", "Produs", "UM", "Cantitate", "Preț", "Valoare"];
  const title = options.title ?? (withConsumption ? "Bon de predare cu consumuri" : "Bon de predare");
  const body = withConsumption
    ? documents.flatMap((d) => [table(head, [product(d)]),
      lineTable({ ...d, places: d.lines.map((l) => context.warehouses.find((w) => w.id === (l.warehouse ?? d.warehouse))?.name ?? "") }, context.items)])
    : [table(head, documents.map(product))];
  return [
    ...docHead(title, "", first.date, []),
    ...body,
    withConsumption ? el("p", {}, el("b", {}, `Total general consumuri: ${spent}`)) : null,
    el("p", {}, el("b", {}, `Total produse: ${made}`)),
    signatures(options.roles ?? [["Gestionar", context.warehouses.find((w) => w.id === first.warehouse)?.keeper], ["Primitor"]]),
  ];
}

/** The note of the warehouse that receives a transfer, with the account that takes each line. */
export function receptionNote(data, context, types) {
  const [from, to] = [data.warehouse, data.target].map((id) => context.warehouses.find((w) => w.id === id));
  const account = (l) => {
    const item = context.items.find((i) => i.id === (l.target ?? l.item));
    const own = types.find((t) => t.code === item?.item_type)?.account;
    return own === "371" && to?.analytic_371 ? to.analytic_371 : own;
  };
  const rows = data.lines.map((l) => {
    const item = context.items.find((i) => i.id === (l.target ?? l.item));
    return [item.code, item.name, item.unit, account(l), short(l.quantity), price2(l.price), money(l.value), "0.00"];
  });
  return [
    ...docHead("Notă de recepție și constatare de diferențe", data.number, data.date,
      [`Gestiunea: ${to?.name ?? ""}`, `Furnizor: ${app.firm.name}`, `Nr. document: ${data.number}`, from && `Din gestiunea: ${from.name}`]),
    table(["Cod", "Denumire", "UM", "Cont debitor", "Cantitate", "Preț unitar", "Valoare", "TVA"],
      [...rows, ["", "Total", "", "", "", "", total(data.lines), "0.00"], ["", "Total valoare + TVA", "", "", "", "", total(data.lines), ""]]),
    signatures([["Comisia de recepție"], ["Primit în gestiune", to?.keeper]]),
  ];
}

/** The paper that goes with the goods of a transfer: their cost and their sale value. */
export function deliveryNote(data, context) {
  const [from, to] = [data.warehouse, data.target].map((id) => context.warehouses.find((w) => w.id === id));
  const rows = data.lines.map((l) => {
    const item = context.items.find((i) => i.id === (l.target ?? l.item));
    const sale = (Math.round(Number(l.quantity) * Number(item.price_with_vat) * 100) / 100).toFixed(2);
    return { sale, cells: [item.code, item.name, item.unit, short(l.quantity), price2(l.price), money(l.value), price2(item.price_with_vat)] };
  });
  return [
    ...docHead("Aviz de însoțire a mărfii", data.number, data.date, [`Furnizor: ${app.firm.name}`, `Destinatar: ${app.firm.name}`,
      `Gestiunea predătoare: ${from?.name ?? ""}`, `Gestiunea primitoare: ${to?.name ?? ""}`, "Moneda: RON", "Mențiune: Fără factură (transfer între gestiuni).",
      "Delegat: ......................  Mijloc de transport: ......................"]),
    table(["Nr. crt.", "Cod", "Denumire", "UM", "Cantitate", "Preț unitar", "Valoare", "Preț vânzare cu TVA"],
      [...rows.map((r, i) => [i + 1, ...r.cells]), ["", "", "Total", "", "", "", total(data.lines), ""],
        ["", "", "Valoare de vânzare cu TVA", "", "", "", "", money(sum(rows, (r) => r.sale))]]),
    signatures([["Expediat de (gestionar)", from?.keeper], ["Delegat"], ["Primit (gestionar)", to?.keeper]]),
  ];
}

/** The documents of a day added up by article. */
export function cumulated(documents, context, title, options = {}) {
  // A load and a discharge do not add up: every line stands under its operation and warehouse.
  if (documents[0]?.kind === "special") {
    const groups = new Map();
    for (const d of documents) {
      for (const l of d.lines) {
        const key = `${Number(l.quantity) > 0 ? "Încărcare" : "Descărcare"} cantitate, ${context.warehouses.find((w) => w.id === (l.warehouse ?? d.warehouse))?.name ?? ""}`;
        groups.set(key, [...(groups.get(key) ?? []), [d.number, l.code, l.name, l.unit, short(l.quantity.replace("-", "")), price2(l.price), money(l.value.replace("-", ""))]]);
      }
    }
    return [...docHead(title, "", documents[0].date),
      ...[...groups].flatMap(([name, rows]) => [el("h2", {}, name), table(["Nr. int.", "Cod", "Denumire", "UM", "Cantitate", "Preț unitar", "Valoare"], rows)]),
      signatures([["Întocmit"], ["Gestionar"], ["Aprobat"]])];
  }
  const add = (totals, key, row) => {
    const found = totals.get(key) ?? { ...row, quantity: 0, value: 0 };
    found.quantity += Number(row.quantity);
    found.value += Math.round(Number(row.value) * 100);
    totals.set(key, found);
  };
  const lines = new Map();
  const products = new Map();
  for (const d of documents) {
    for (const l of d.lines) add(lines, l.code, { code: l.code, name: l.name, unit: l.unit, quantity: l.quantity, value: l.value });
    const item = context.items.find((i) => i.id === d.item);
    if (item) add(products, item.code, { code: item.code, name: item.name, unit: item.unit, quantity: d.quantity, value: d.value });
  }
  const rows = (map) => [...map.values()].map((l) => [l.code, l.name, l.unit, short(l.quantity.toFixed(3)), money((l.value / 100).toFixed(2))]);
  const head = ["Cod", "Denumire", "UM", "Cantitate", "Valoare"];
  const made = products.size && !options.onlyLines;
  return [
    ...docHead(title, "", documents[0]?.date, [`Documentele: ${documents.map((d) => d.number).join(", ")}`]),
    made ? el("h2", {}, "Produse") : null,
    made ? table(head, rows(products)) : null,
    options.onlyProduct ? null : el("h2", {}, products.size ? "Consumuri" : "Articole"),
    options.onlyProduct ? null : table(head, rows(lines)),
    signatures([["Întocmit"], ["Gestionar"], ["Aprobat"]]),
  ];
}

/** The decision that names the committee of a stocktaking, ready to fill and print. */
export function stocktakingDecision(holder, warehouse, date) {
  const form = el("form", { class: "form" },
    field("Număr decizie", "number", ""), field("Data deciziei", "decided", date, { type: "date" }),
    field("Președintele comisiei", "president", ""), field("Membru 1", "first", ""), field("Membru 2", "second", ""),
    field("Perioada inventarierii", "period", roDate(date)), field("Administrator", "administrator", ""));
  // The text can be corrected on the page before it is printed or saved as PDF.
  const sheet = el("article", { class: "decision", contenteditable: "true", "aria-label": "Textul deciziei" });
  const draw = () => {
    const v = values(form);
    const dots = "......................";
    sheet.replaceChildren(...docHead("Decizie de inventariere", v.number, v.decided),
      el("p", {}, "Administratorul entității, în temeiul Legii contabilității nr. 82/1991 și al normelor privind inventarierea aprobate prin OMFP nr. 2861/2009, decide:"),
      el("p", {}, `1. Se inventariază bunurile din gestiunea ${warehouse?.name ?? dots}, gestionar ${warehouse?.keeper || dots}, în perioada ${v.period || dots}.`),
      el("p", {}, `2. Comisia de inventariere: președinte ${v.president || dots}, membri ${v.first || dots} și ${v.second || dots}.`),
      el("p", {}, "3. Comisia cere gestionarului declarația scrisă de inventar, inventariază faptic, completează listele de inventariere și prezintă procesul verbal cu rezultatele."),
      signatures([["Administrator", v.administrator], ["Președintele comisiei", v.president], ["Gestionar", warehouse?.keeper]]));
  };
  form.addEventListener("input", draw);
  draw();
  holder.replaceChildren(el("h2", {}, "Decizie de inventariere"), form,
    el("div", { class: "bar" }, button("Tipăresc decizia", () => printSheet(...[...sheet.childNodes].map((n) => n.cloneNode(true))))), sheet);
}

/** A warranty certificate with the settings remembered for the next one, as the reference program has it:
 * the tab of the articles and the tab of what every certificate carries. `source` is the
 * invoice or the transfer: `{ title, date, number, buyer, notes }`; without a number the
 * certificates are counted. `lines`: `{ code, name, unit, quantity, serials, item }`. */
export async function warrantyForm(holder, source, lines) {
  const [stored, saved] = await Promise.all([book("GET", `/screen-settings${query({ key: "warranty" })}`), picture(`${base()}/goods/images/warranty`)]);
  const setup = { heading: "Certificat de garanție", column: "Garanție", number: "0", months: "24", seller: app.firm.name, service: "", header: "", terms: "Garanția se acordă pentru defecte de fabricație, în condiții normale de utilizare.", page_footer: "", code: false,
    document_info: false, item_info: false, ...(stored.value ? JSON.parse(stored.value) : {}) };
  const rows = lines.map((line) => ({ line, ok: tickBox(`Ok ${line.name}`, false), serial: small(`Serie ${line.name}`, line.serials ?? "", { size: "7" }),
    text: small(`Text suplimentar ${line.name}`, line.item?.notes ?? "", { size: "10" }), months: small(`Garanție ${line.name} (luni)`, setup.months, { size: "3" }) }));
  const written = (label, name) => el("label", { class: "wide" }, label, el("textarea", { name, rows: "2" }, setup[name]));
  const buyer = source.buyer ?? {};
  const articles = el("fieldset", {},
    field("Număr certificat", "number", source.number ?? String((Number(setup.number) || 0) + 1)), field("Data", "date", source.date, { type: "date" }), field("Data livrării", "delivered", source.date, { type: "date" }),
    field("Cumpărător", "buyer", buyer.name ?? ""), field("Adresa cumpărătorului", "address", buyer.address ?? ""),
    field("Durata garanției (luni)", "months", setup.months, { type: "number", min: "0", oninput: (e) => rows.forEach((row) => { row.months.value = e.target.value; }) }),
    el("div", { class: "wide" }, table(["Serie", "Cod", "Denumire", "Text suplimentar", "UM", "Garanție", "P.V. fără TVA", "P.V. cu TVA", "Ok"],
      rows.map((r) => [r.serial, r.line.code, r.line.name, r.text, r.line.unit, r.months, price4(r.line.item?.price ?? "0"), price4(r.line.item?.price_with_vat ?? "0"), r.ok]))));
  const shown = el("img", { class: "logo", alt: "Antetul certificatului", ...(saved ? { src: saved } : { hidden: true }) });
  const picked = el("input", { type: "file", accept: "image/png,image/jpeg", "aria-label": "Antet (imagine)" });
  let header = saved;
  picked.addEventListener("change", guarded(async () => {
    if (!picked.files[0]) return;
    await api("PUT", `${base()}/goods/images/warranty`, picked.files[0]);
    header = await picture(`${base()}/goods/images/warranty`);
    shown.src = header;
    shown.hidden = false;
    say("Imaginea a fost salvată");
  }));
  const settings = el("fieldset", { hidden: true },
    el("label", { class: "wide" }, "Antet (imagine)", fileField(picked)), el("div", { class: "wide" }, shown),
    el("label", { class: "wide" }, "Titlu", el("input", { name: "heading", value: setup.heading })), field("Titlul coloanei de garanție", "column", setup.column), written("Text antet", "header"), written("Condiții de garanție", "terms"),
    written("Text final pagină", "page_footer"), field("Vânzător", "seller", setup.seller), field("Unitate service", "service", setup.service), check("Includ codul de articol", "code", setup.code),
    check("Afișez informațiile suplimentare ale documentului", "document_info", setup.document_info), check("Afișez informațiile suplimentare ale articolului", "item_info", setup.item_info));
  const parts = { articles, settings };
  const tabs = el("div", { class: "wide" });
  const show = (active) => {
    for (const [key, part] of Object.entries(parts)) part.hidden = key !== active;
    tabs.replaceChildren(tabBar([["articles", "Articole"], ["settings", "Setări"]], active, show));
  };
  show("articles");
  panel(holder, "Certificat de garanție", [tabs, articles, settings], async (v) => {
    const chosen = rows.filter((row) => row.ok.checked);
    if (!chosen.length) return say("Bifați articolele din garanție", true);
    const kept = { heading: v.heading, column: v.column, number: source.number ? setup.number : v.number, months: v.months, seller: v.seller, service: v.service, header: v.header, terms: v.terms,
      page_footer: v.page_footer, code: v.code, document_info: v.document_info, item_info: v.item_info };
    // Who may only look keeps nothing, and prints all the same.
    await book("PUT", "/goods/settings/warranty", { value: JSON.stringify(kept) })
      .catch((error) => { if (!error.message.startsWith("Nu aveți dreptul")) throw error; });
    const serials = chosen.some((r) => r.serial.value.trim());
    const head = ["Nr. crt.", ...(v.code ? ["Cod"] : []), "Denumire", "UM", "Cantitate", v.column, ...(serials ? ["Serie"] : []), ...(v.item_info ? ["Informații suplimentare"] : [])];
    const offered = table(head, chosen.map((r, i) => [i + 1, ...(v.code ? [r.line.code] : []), r.line.name, r.line.unit, short(r.line.quantity),
      Number(r.months.value) ? `${r.months.value} luni` : "", ...(serials ? [r.serial.value.trim()] : []), ...(v.item_info ? [r.text.value.trim()] : [])]));
    // A foot of a table is printed again on every page.
    if (v.page_footer) offered.querySelector("table").append(el("tfoot", {}, el("tr", {}, el("td", { colSpan: head.length, class: "pre wrap" }, v.page_footer))));
    const paragraph = (text) => (text ? el("p", { class: "pre" }, text) : null);
    const fact = (label, value) => (value ? el("div", {}, `${label}: ${value}`) : null);
    const f = app.firm;
    const image = header ? el("img", { class: "letterhead", src: header, alt: "" }) : null;
    // The picture must be there before the sheet goes to the printer.
    if (image) await image.decode().catch(() => {});
    printSheet(el("div", { class: "paper" }, page(image,
      el("div", { class: "two" }, el("div", {}, el("strong", {}, v.seller), fact("Cod fiscal", f.tax_code), fact("Reg. Com.", f.trade_register)),
        el("div", {}, fact("Adresa", [f.address, f.city, f.county].filter(Boolean).join(", ")), fact("Banca", f.bank_1), fact("Cont", f.iban_1))),
      el("h1", { class: "centred" }, v.heading),
      el("div", {}, fact("Număr", v.number), fact("Data", roDate(v.date)), fact("Document", source.title),
        fact("Client", [v.buyer, buyer.tax_code && `CIF ${buyer.tax_code}`, buyer.trade_register && `RC ${buyer.trade_register}`].filter(Boolean).join(", ")),
        fact("Adresa", v.address), fact("Data livrării", v.delivered && roDate(v.delivered))),
      paragraph(v.header), offered, v.document_info ? paragraph(source.notes) : null, paragraph(v.terms),
      v.service ? el("p", {}, `Service: ${v.service}`) : null, signatures([["Vânzător", v.seller], ["Cumpărător", v.buyer]]))));
  }, "_Tipărire");
}

/* Spreadsheets */

const fieldNames = { cod: "Cod", denumire: "Denumire", cantitate: "Cantitate", um: "UM", pret: "Preț", tip: "Tip (cod)", den_tip: "Denumire tip",
  pret_vanz: "Preț vânzare cu TVA", gestiune: "Gestiune (cod)", den_gest: "Denumire gestiune", grupa: "Grupa", cod_bare: "Cod de bare", lot: "Lot",
  valabilitate: "Valabilitate", data: "Data", activitate: "Activitate" };

/** What was pasted from a spreadsheet as a file. Without names in its first row the columns are numbered. */
function pastedFile(text) {
  const rows = pastedRows(text);
  const width = Math.max(...rows.map((r) => r.length));
  const named = rows[0].every((cell) => !/^-?[\d.,]+$/.test(cell));
  const titles = named ? [] : [Array.from({ length: width }, (_, i) => `Coloana ${i + 1}`)];
  // Each row gets every cell, so that the separator is seen in a single column too.
  const lines = [...titles, ...rows].map((r) => `${Array.from({ length: width }, (_, i) => `"${(r[i] ?? "").replaceAll('"', '""')}"`).join("\t")}`);
  return new File([lines.join("\n")], "lipire.txt");
}

/**
 * The choice of a file, or of cells pasted from a spreadsheet, and of what each column is, then
 * `send(file, mapping, values)`. `list` names the fields: `fields` of the opening stock,
 * `line_fields` or `product_fields`.
 */
export function filePanel(holder, title, list, extra, send) {
  const file = el("input", { type: "file", accept: ".xlsx,.xls,.csv,.txt,.dbf", "aria-label": "Fișierul" });
  const pasted = el("textarea", { rows: "3", "aria-label": "Lipire din foaia de calcul" });
  const mapping = el("fieldset", { class: "mapping" }, el("legend", {}, "Coloanele fișierului"));
  mapping.hidden = true;
  let source = null;
  let known = "";
  const read = guarded(async () => {
    mapping.hidden = true;
    mapping.replaceChildren(el("legend", {}, "Coloanele fișierului"));
    source = file.files[0] ?? (pasted.value.trim() ? pastedFile(pasted.value) : null);
    if (!source) return;
    const found = await upload("/goods/columns", source);
    mapping.append(...found.columns.map((column) => el("label", {}, column, el("select", { "data-column": column },
      el("option", { value: "" }, "Nepreluat"),
      ...found[list].map((f) => el("option", { value: f, selected: found.proposed[column] === f }, fieldNames[f] ?? f))))));
    mapping.hidden = false;
  });
  file.addEventListener("change", () => { pasted.value = known = ""; return read(); });
  // The columns show as soon as the cells are there, and only once for the same cells.
  const cells = () => {
    if (pasted.value === known) return;
    known = pasted.value;
    file.value = "";
    read();
  };
  pasted.addEventListener("change", cells);
  pasted.addEventListener("paste", () => setTimeout(cells));
  panel(holder, title, [el("label", {}, "Fișier XLSX (recomandat), XLS, CSV sau DBF", fileField(file)),
    el("label", { class: "wide" }, "sau lipiți celulele copiate din foaia de calcul", pasted), ...extra, mapping], async (v) => {
    if (!source) return say("Alegeți fișierul sau lipiți celulele", true);
    const chosen = Object.fromEntries([...mapping.querySelectorAll("select")].map((s) => [s.dataset.column, s.value]));
    await send(source, chosen, v);
  }, "Importă");
}

const imported = (r) => [`Linii adăugate: ${r.lines}, valoare ${money(r.value)}`, `Articole noi: ${r.items_added}, gestiuni noi: ${r.warehouses_added}`,
  `Documente nevalidate: ${r.documents.join(", ")}`, ...r.warnings.slice(0, 10)].join("\n");

/** The ways to bring in the opening stock, into the start month that `month` gives. */
export function openingTools(holder, month) {
  const done = async (result) => {
    await refresh();
    await open("openingStock");
    say(imported(result));
  };
  return [
    button("Preluare din Excel", async () => {
      const [types, warehouses, groups] = await Promise.all(["/item-types", "/warehouses", "/groups/items"].map((p) => book("GET", p)));
      filePanel(holder, "Preluare stocuri din fișier", "fields", [
        el("p", { class: "note wide" }, "Primul rând are numele coloanelor. Obligatorii: denumire, cantitate, preț de achiziție. Citirea se oprește la primul rând sau prima coloană fără date."),
        choice("Tip de articol implicit", "item_type", [["", ""], ...types.filter((t) => !t.unstocked).map((t) => [t.code, `${t.code} ${t.name}`])], ""),
        lookup("Gestiune implicită", "warehouse", warehouses.filter((w) => w.kind === "quantity"), ""),
        lookup("Grupa implicită", "group", groups, ""),
      ], async (file, mapping, v) => {
        const options = { mapping, month: month(), item_type: v.item_type || null, warehouse: idOrNull(v.warehouse), group: idOrNull(v.group) };
        await done(await upload("/goods/opening-stock", file, { options: JSON.stringify(options) }));
      });
    }),
    button("Machetă Excel", () => saveFile(`${base()}/goods/opening-stock/template`)),
    button("Preluare din altă societate", async () => {
      const companies = (await call("GET", "")).filter((c) => c.code !== app.firm.code);
      if (!companies.length) return say("Nu există altă societate", true);
      panel(holder, "Preluare stocuri din altă societate", [
        choice("Societatea sursă", "source", companies.map((c) => [c.code, `${c.code} ${c.name}`]), companies[0].code),
        el("p", { class: "note wide" }, "Se preiau cantitățile și valorile de la sfârșitul zilei dinaintea lunii de începere. Articolele și gestiunile se potrivesc după cod."),
      ], async (v) => done(await book("POST", "/goods/opening-stock/take-over", { source: v.source, month: month() })), "Transfer firma selectată");
    })];
}

/** Production notes from a list of products, one for each row, with the lines of their recipes. */
export async function importProducts(holder, warehouses) {
  const places = warehouses.filter((w) => w.kind === "quantity");
  filePanel(holder, "Import produse", "product_fields", [
    el("p", { class: "note wide" }, "Fiecare rând face un bon de producție nevalidat, cu consumurile din rețetă. Obligatorii: codul (sau codul de bare, denumirea) și cantitatea. Fără dată, bonul este de azi."),
    lookup("Gestiune implicită", "warehouse", places, places.length === 1 ? places[0].id : ""),
  ], async (file, mapping, v) => {
    const options = { mapping, warehouse: idOrNull(v.warehouse) };
    const made = await upload("/goods/productions", file, { options: JSON.stringify(options) });
    app.stock.production.id = made.ids.at(-1);
    const outside = made.first < app.from || made.last > app.to;
    await open("production");
    say([`Bonuri de producție nevalidate: ${made.numbers.length} (${made.numbers.slice(0, 20).join(", ")}${made.numbers.length > 20 ? "..." : ""})`,
      made.without_recipe.length ? `Fără rețetă, completați consumurile: ${made.without_recipe.slice(0, 10).join(", ")}` : "",
      outside ? "Unele au data în afara intervalului afișat" : ""].filter(Boolean).join("\n"));
  });
}

/** Lines of a stock document from a file, and the counting list as a workbook. */
export function lineImportTools({ current, kind, holder, reload }) {
  const importing = ["transfer", "consumption", "production", "count"].includes(kind);
  return [
    ...(importing && !current.validated ? [button("Import din Excel", () => filePanel(holder, `Import linii în documentul ${current.number}`, "line_fields", [
      el("p", { class: "note wide" }, kind === "count"
        ? "Coloane: cod (sau cod_bare, denumire) și cantitate = stocul faptic. Articolele fără cantitate rămân neschimbate."
        : "Coloane: cod (sau cod_bare, denumire) și cantitate; opțional preț."),
    ], async (file, mapping) => {
      const count = await upload(`/stock-documents/${current.id}/import`, file, { options: JSON.stringify(mapping) });
      await reload();
      say(`Linii importate: ${count}`);
    }))] : []),
    ...(kind === "count" ? [button("Export Excel", () => saveFile(`${base()}/stock-documents/${current.id}/count-sheet`))] : []),
  ];
}

/* Projects of a line */

export function chooseProject(holder, { path, projects, chosen, name, done }) {
  panel(holder, `Proiect ${name}`, [lookup("Proiect", "project", projects, chosen)], async (v) => {
    await book("PUT", path, { project: idOrNull(v.project) });
    await done();
  });
}

/* Items: what they have besides their own row */

/** The materials of the deposit packaging, by the key that the books keep. */
export const materials = [["", ""], ["plastic", "PET"], ["glass", "Sticlă"], ["metal", "Aluminiu"]];

/** The fields of the item form for its flags; the second result saves them. */
export async function flagFields(item) {
  const [flags, codes, packed] = await Promise.all([book("GET", "/goods/item-flags"), book("GET", "/reverse-codes"),
    // A user without the right to the packaging edits the rest of the article.
    book("GET", "/sgr/items").catch(() => null)]);
  const found = flags.find((f) => f.item === item.id) ?? { lots: false, d394_code: "" };
  const own = packed?.find((s) => s.item === item.id) ?? { volume: null, material: "", packaging: null };
  // A packaging has its volume and material; another article names the packaging it comes in.
  const litres = own.volume ? String(own.volume / 1000) : "";
  const bottle = [field("Volum (litri)", "volume", litres, { inputmode: "decimal" }), choice("Tip material", "material", materials, own.material)];
  const link = lookup("Ambalaj SGR / Taxă verde", "packaging", (packed ?? []).filter((s) => s.volume).map((s) => ({ id: s.item, code: s.code, name: s.name })), own.packaging);
  const nodes = [
    ...(app.options.lot_tracking ? [check("Cu loturi", "lots", found.lots)] : []),
    choice("Cod produs taxare inversă (D394)", "d394_code", [["", ""], ...codes.map(([code, name]) => [code, `${code} ${name}`])], found.d394_code),
    ...(packed ? [...bottle, link] : []),
  ];
  const shown = (type) => {
    for (const node of bottle) node.hidden = type !== "GR";
    link.hidden = type === "GR" || !packed?.some((s) => s.volume);
  };
  const save = async (saved, v) => {
    const lots = app.options.lot_tracking ? v.lots : found.lots;
    if (lots !== found.lots || v.d394_code !== found.d394_code) await book("PUT", "/goods/item-flags", { item: saved.id, lots, d394_code: v.d394_code });
    if (!packed) return;
    if (saved.item_type === "GR") {
      if (v.volume === litres && v.material === own.material) return;
      await book("PUT", "/sgr/items", { item: saved.id, volume: v.volume ? Math.round(Number(v.volume.replace(",", ".")) * 1000) : null, material: v.material });
    } else if (v.packaging !== String(own.packaging ?? "")) {
      await book("PUT", "/sgr/items", { item: saved.id, packaging: idOrNull(v.packaging) });
    }
  };
  return [nodes, save, shown];
}

/** A text input of a code with a list filled by the search of the code list. */
export function codeInput(label, name, list, value) {
  const data = el("datalist", { id: `codes-${list}` });
  const input = el("input", { name, value, list: data.id, autocomplete: "off" });
  input.addEventListener("input", guarded(async () => {
    const text = input.value.trim();
    if (text.length < 2) return;
    const found = await book("GET", `/goods/codes${query({ list, query: text })}`);
    data.replaceChildren(...found.map((c) => el("option", { value: list === "nc" ? c.code : c.code.slice(0, 8) }, `${c.code} ${c.name}`)));
  }));
  return el("label", {}, label, input, data);
}

/** The NC and CPV lists, each on its page, with quick search. */
export function codeLists(holder, list = "nc") {
  const result = el("div");
  const search = field("Căutare după cod sau denumire", "search", "", { type: "search" });
  search.querySelector("input").addEventListener("input", guarded(async (event) => {
    const found = await book("GET", `/goods/codes${query({ list, query: event.target.value })}`);
    result.replaceChildren(table(["Cod", "Denumire"], found.map((c) => [c.code, el("span", { class: "wrap" }, c.name)])),
      el("p", { class: "note" }, found.length === 200 ? "Se arată primele 200. Restrângeți căutarea." : `Coduri găsite: ${found.length}`));
  }));
  holder.replaceChildren(el("h2", {}, "Coduri NC și CPV"),
    el("div", { class: "bar" }, ...[["nc", "Coduri NC"], ["cpv", "Coduri CPV"]].map(([key, label]) =>
      button(label, () => codeLists(holder, key), { "aria-pressed": String(key === list) })), search,
    button("Închid", () => holder.replaceChildren())), result);
  search.querySelector("input").focus();
}

// What a printed offer can show beside the name: the key, the tick in „Setări”, the column head.
const offerColumns = [
  ["code", "Includ codul de articol", "Cod"],
  ["price", "Arăt prețul de vânzare fără TVA", "Preț fără TVA"],
  ["price_with_vat", "Arăt prețul de vânzare cu TVA", "Preț cu TVA"],
  ["unit", "Arăt unitatea de măsură", "UM"],
  ["warranty", "Arăt garanția", "Garanție"],
  ["info", "Arăt informațiile suplimentare", "Informații suplimentare"],
  ["stock", "Arăt stocul", "Stoc"],
];
// The order of the printed columns. The code stands before the name, the others after it.
const offerOrder = ["unit", "info", "price", "price_with_vat", "stock", "warranty"];

/** Offer lists of the items: what stands in them on one tab, how they look on the other. */
export async function offers(holder, items, levels) {
  const [stored, groups] = await Promise.all([book("GET", `/screen-settings${query({ key: "offers" })}`), book("GET", "/groups/items")]);
  const setup = { header: "", title: "Ofertă de preț", footer: "", page_footer: "", decimals: 2, logo: false, texts: {}, warranties: {}, ...(stored.value ? JSON.parse(stored.value) : {}) };
  const rows = items.filter((i) => !i.blocked).map((item) => ({
    item,
    ok: tickBox(`Ok ${item.name}`, true),
    text: small(`Text suplimentar ${item.name}`, setup.texts[item.id] ?? item.notes, { size: "22" }),
    warranty: small(`Garanție ${item.name}`, setup.warranties[item.id] ?? ""),
  }));
  const list = table(["Grupa", "Cod", "Denumire", "Text suplimentar", "UM", "Garanție", "Preț fără TVA", "Preț cu TVA", "Ok"], rows.map(({ item, ok, text, warranty }) =>
    [groups.find((g) => g.id === item.group)?.name, item.code, item.name, text, item.unit, warranty, Number(item.price).toFixed(4), Number(item.price_with_vat).toFixed(4), ok]));
  const group = choice("Grupa", "group", [["", "Toate grupele"], ...groups.map((g) => [String(g.id), `${g.code} ${g.name}`])], "");
  const inGroup = (row) => {
    const chosen = group.querySelector("select").value;
    return !chosen || String(row.item.group) === chosen;
  };
  group.addEventListener("change", () => list.querySelectorAll("tbody tr").forEach((tr, at) => { tr.hidden = !inGroup(rows[at]); }));
  const tickAll = (on) => () => rows.filter(inGroup).forEach((row) => { row.ok.checked = on; });
  const logo = el("input", { type: "file", accept: "image/png,image/jpeg", "aria-label": "Antet (imagine)" });
  logo.addEventListener("change", guarded(async () => {
    if (!logo.files.length) return;
    await api("PUT", `${base()}/goods/images/offer`, logo.files[0]);
    say("Imaginea a fost salvată");
  }));
  const written = (label, name) => el("label", { class: "wide" }, label, el("textarea", { name, rows: "2" }, setup[name]));
  const articles = el("fieldset", {}, el("div", { class: "bar wide" }, field("Data", "date", newDate(), { type: "date" }), group,
    button("Bifez tot", tickAll(true)), button("Debifez tot", tickAll(false))), el("div", { class: "wide" }, list));
  const settings = el("fieldset", { hidden: true },
    el("label", { class: "wide" }, "Antet (imagine)", fileField(logo)), check("Afișez imaginea", "logo", setup.logo),
    el("label", { class: "wide" }, "Titlu", el("input", { name: "title", value: setup.title })),
    written("Text antet", "header"), written("Text final", "footer"), written("Text final pagină", "page_footer"),
    ...offerColumns.map(([key, tick]) => check(tick, `show_${key}`, setup[`show_${key}`])),
    choice("Număr zecimale preț", "decimals", [0, 1, 2, 3, 4].map((n) => [String(n), String(n)]), String(setup.decimals)));
  const parts = { articles, settings };
  const tabs = el("div", { class: "wide" });
  const show = (active) => {
    for (const [key, part] of Object.entries(parts)) part.hidden = key !== active;
    tabs.replaceChildren(tabBar([["articles", "Articole"], ["settings", "Setări"]], active, show));
  };
  show("articles");
  panel(holder, "Liste de oferte", [tabs, articles, settings], async (v) => {
    const own = (read, usual) => Object.fromEntries(rows.map((row) => [row.item.id, read(row), usual(row)])
      .filter(([, value, other]) => value !== other).map(([id, value]) => [id, value]));
    const kept = {
      header: v.header, title: v.title, footer: v.footer, page_footer: v.page_footer, logo: v.logo, decimals: Number(v.decimals),
      texts: own((row) => row.text.value.trim(), (row) => row.item.notes), warranties: own((row) => row.warranty.value.trim(), () => ""),
      ...Object.fromEntries(offerColumns.map(([key]) => [`show_${key}`, v[`show_${key}`]])),
    };
    await book("PUT", "/goods/settings/offers", { value: JSON.stringify(kept) });
    const chosen = rows.filter((row) => row.ok.checked && inGroup(row));
    if (!chosen.length) return say("Bifați articolele din ofertă", true);
    const price = (value) => Number(value ?? 0).toFixed(kept.decimals);
    const cell = {
      code: ({ item }) => item.code,
      unit: ({ item }) => item.unit,
      info: ({ text }) => text.value.trim(),
      price: ({ item }) => price(item.price),
      price_with_vat: ({ item }) => price(item.price_with_vat),
      stock: ({ item }) => short(levels.filter((l) => l.item === item.id).reduce((s, l) => s + Number(l.quantity), 0).toFixed(3)),
      warranty: ({ warranty }) => warranty.value.trim(),
    };
    const head = Object.fromEntries(offerColumns.map(([key, , title]) => [key, title]));
    const before = kept.show_code ? ["code"] : [];
    const after = offerOrder.filter((key) => kept[`show_${key}`]);
    const offered = table([...before.map((key) => head[key]), "Denumire", ...after.map((key) => head[key])],
      chosen.map((row) => [...before.map((key) => cell[key](row)), row.item.name, ...after.map((key) => cell[key](row))]));
    // A foot of a table is printed again on every page.
    if (kept.page_footer) offered.querySelector("table").append(el("tfoot", {}, el("tr", {}, el("td", { colSpan: before.length + after.length + 1, class: "pre wrap" }, kept.page_footer))));
    const image = kept.logo ? el("img", { class: "logo", src: await picture(`${base()}/goods/images/offer`), alt: "" }) : null;
    // The picture must be there before the sheet goes to the printer.
    if (image) await image.decode().catch(() => say("Nu există nicio imagine salvată", true));
    const paragraph = (text) => (text ? el("p", { class: "pre" }, text) : null);
    printSheet(page(image, paragraph(kept.header), el("h1", {}, kept.title),
      el("p", {}, `${app.firm.name} | ${roDate(v.date || newDate())}`), offered, paragraph(kept.footer)));
  }, "_Tipărire");
}

/* Barcode scanning: a scanner types the code and Enter, on any list of articles */

const articleLists = ["item", "component", "bottle", "packaging", "component_item", "alternative", "target"];
let scanned = "";
let scannedAt = 0;

/** Takes the article of the list that has this barcode; false when none has it. */
function takeScanned(select, code) {
  const found = [...select.options].find((o) => o.dataset.barcode === code);
  if (!found) return false;
  select.value = found.value;
  select.dispatchEvent(new Event("input", { bubbles: true }));
  select.dispatchEvent(new Event("change", { bubbles: true }));
  return true;
}

document.addEventListener("keydown", (event) => {
  // A list that is typed in stands right after its field.
  const typed = event.target.matches?.("input.combo") ? event.target : null;
  const select = typed ? typed.nextElementSibling : event.target;
  if (!(select instanceof HTMLSelectElement) || !articleLists.includes(select.name || select.dataset.keyName)) return;
  if (typed) {
    // Anything else that is typed stays what it was: a search or a new name.
    if (event.key !== "Enter" || !takeScanned(select, typed.value.trim())) return;
    event.preventDefault();
    event.stopPropagation();
    return;
  }
  // A scanner types its keys quickly one after another.
  if (event.timeStamp - scannedAt > 500) scanned = "";
  scannedAt = event.timeStamp;
  if (event.key.length === 1 && !event.ctrlKey && !event.altKey && !event.metaKey) {
    scanned += event.key;
    if (scanned.length > 3) event.preventDefault();
    return;
  }
  if (event.key !== "Enter" || scanned.length < 4) return;
  const code = scanned;
  scanned = "";
  event.preventDefault();
  event.stopPropagation();
  if (!takeScanned(select, code)) say(`Niciun articol cu codul ${code} în listă`, true);
}, true);

/** The annex of a sale with the barcodes and weights of its articles. */
export function weightAnnex(sale, lines, items, bars) {
  const rows = lines.filter((l) => l.item).map((l) => {
    const item = items.find((i) => i.id === l.item);
    const weight = Number(item?.weight ?? 0) * Number(l.quantity);
    const code = el("div", { class: "bars" }, bars(item?.barcode ?? "") ?? "");
    return { weight, cells: [l.name, short(l.quantity), l.unit, code, item?.barcode ?? "", weight ? short(weight.toFixed(3)) : ""] };
  });
  printSheet(page(...docHead("Anexă cu coduri de bare și greutăți la factura", sale.number, sale.date, [`Client: ${sale.partner_name}`]),
    table(["Denumire", "Cantitate", "UM", "Cod de bare", "Cod", "Greutate (kg)"], [...rows.map((r) => r.cells), ["Total", "", "", "", "", short(rows.reduce((s, r) => s + r.weight, 0).toFixed(3))]])));
}
