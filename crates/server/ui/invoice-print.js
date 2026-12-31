// The invoice and the delivery note on paper, and the reference program's window before them: "Tipărire",
// "Configurare" and "Mai multe". A form ("Formular facturi 1" and the others) keeps what is
// chosen; what concerns one print only, as the data of the client, is not kept.
import { api } from "./auth.js";
import { code128 } from "./code128.js";
import { panel as window_ } from "./common.js";
import { fileField } from "./file-field.js";
import { mailState, sendInvoice } from "./mail.js";
import { linkBar } from "./online.js";
import { printWith, table, tabBar } from "./panel.js";
import { mailDrafts, party, receiptSlip, settlesText, signatures } from "./sales-print.js";
import { app, ask, book, button, cents, check, choice, el, field, guarded, money, picture, query, roDate, saveFile, say, short, values } from "./ui.js";

const fixedForms = ["Formular facturi 1", "Formular avize", "Formular facturi 2", "Formular facturi 3", "Formular PDF"];
// What the server gives a form that was never saved.
const usual = { language: "", codes: false, notes: true, weight: true, bank: true, serials: false, reference_rate: false, client_info: false,
  header_info: true, extra_info_1: "", extra_info_2: "", extra_info_3: "", client_balance: false, collections: false, seller_contact: "",
  buyer_contact: true, iban_3: "", bank_3: "", iban_4: "", bank_4: "", paper: "A5", copies: 1, receipt: false, logo: false, cnp: false,
  item_info: null, numeric_barcode: false, nc: false, no_values: false, qty_decimals: 3, price_decimals: 4, barcode: false,
  company_code: "", preprinted: false, places: {} };

const lei = (value) => `${money(value)} lei`;
const line = (label, value) => (value ? el("div", {}, `${label}: ${value}`) : null);
const paragraph = (text, props = {}) => (text ? el("p", { class: "pre", ...props }, text) : null);
/** A number with at least `keep` decimals. Those that it has are never cut. */
const figures = (text, keep) => {
  const [whole, part = ""] = text.split(".");
  return money(`${whole}.${part.replace(/0+$/, "").padEnd(keep, "0")}`).replace(/\.$/, "");
};

const english = { "seria": "series", "Factură": "Invoice", "Factură simplificată": "Simplified invoice", "Aviz de însoțire a mărfii": "Delivery note",
  "Furnizor": "Supplier", "Client": "Customer", "Nr. crt.": "No.", "Denumirea bunurilor sau serviciilor": "Description", "UM": "Unit", "Cantitate": "Quantity",
  "Preț unitar fără TVA": "Unit price excl. VAT", "Valoare": "Net amount", "Cota TVA": "VAT rate", "TVA": "VAT", "Total": "Total",
  "Total de plată": "Amount due", "Scadență": "Due date", "Data emiterii": "Issue date", "Data livrării": "Delivery date", "Moneda": "Currency",
  "Curs de schimb": "Exchange rate", "Greutate totală": "Total weight", "Adresa de livrare": "Delivery address", "Semnătura furnizorului": "Supplier signature",
  "Semnătura de primire": "Received by", "Emis de": "Issued by", "Primitor": "Received by", "Lot": "Batch", "expiră la": "expires on", "fabricat la": "made on" };

/** A label in the language of the invoice: Romanian, English or both. */
const word = (language) => (text) => {
  const other = english[text];
  if (language === "en") return other ?? text;
  return language === "both" && other ? `${text} / ${other}` : text;
};

/** The text of the collector's bar code, as the reference program makes it: the code of the company, the
 * value without VAT, the number, the date and the total, the sums in bani. */
function collectorText(code, data) {
  const bani = (sum, width) => String(cents(sum)).padStart(width, "0");
  return `${code.padStart(5, "0")}${bani(data.value, 16)}${data.number.replace(/[^\x21-\x7e]/g, "")}${data.date.split("-").reverse().join("")}${bani(data.total, 12)}`;
}

const collectorBars = (o, data) => {
  // Nothing is collected for a storno.
  if (!o.barcode || !o.company_code || cents(data.total) <= 0) return null;
  const text = collectorText(o.company_code, data);
  return el("div", { class: "code128", "data-text": text }, code128(text), el("div", {}, text));
};

/** The customer as this print names him. The CNP of a natural person shows only when asked for,
 * or when something else was typed in its place. */
function customerOf(data, o) {
  const customer = { ...data.customer, ...o.client };
  if (data.person && !o.cnp && customer.tax_code === data.customer.tax_code) customer.tax_code = "";
  return customer;
}

/** The receipt of one cash collection, or with empty places where the money goes. */
function receiptsOf(data, o) {
  const payer = customerOf(data, o);
  const from = (number, what) => ({ name: payer.name, tax_code: payer.tax_code, trade_register: payer.trade_register, county: payer.county,
    city: payer.city, address: payer.address, number, what, note_1: "", note_2: "" });
  if (data.receipts.length) return data.receipts.map((d) => receiptSlip(d, from(d.number, settlesText(d))));
  const blank = { company: data.supplier, number: "", date: "", amount: "", currency: "", words: "" };
  return [receiptSlip(blank, from("", `Contravaloarea facturii ${data.number} din ${roDate(data.date)}`))];
}

/** The invoice as nodes. `o`: the form with what was typed for this print. */
function invoiceSheet(data, o) {
  const t = word(o.language);
  const c = data.currency;
  const note = data.title.startsWith("Aviz");
  // An invoice has its prices and values by law (art. 319 alin. (20)); a delivery note may go without.
  const priced = !(o.no_values && note);
  const lineCells = (l, at) => {
    const name = [el("span", {}, `${o.codes && l.code ? `[${l.code}] ` : ""}${l.name}`),
      l.client_code ? el("span", {}, ` (cod client: ${l.client_code})`) : null];
    const under = [
      o.notes && l.notes,
      (o.item_info ?? o.notes) && l.item_notes !== l.notes && l.item_notes,
      o.nc && l.nc_code && `Cod NC: ${l.nc_code}`,
      o.numeric_barcode && l.barcode && `Cod de bare: ${l.barcode}`,
      o.serials && l.serials.length && `Serii: ${l.serials.join(", ")}`,
      ...l.lots.flatMap((lot) => [[`${t("Lot")} ${lot.code} (${short(lot.quantity)} ${l.unit})`,
        lot.expiry && `${t("expiră la")} ${roDate(lot.expiry)}`, lot.made && `${t("fabricat la")} ${roDate(lot.made)}`].filter(Boolean).join(", "), lot.notes]),
    ].filter(Boolean);
    const money_ = priced ? [
      ...(c ? [l.foreign ? figures(l.foreign[0], o.price_decimals) : "", l.foreign ? money(l.foreign[1]) : ""] : []),
      figures(l.price, o.price_decimals), money(l.value), `${short(l.rate)}%`, money(l.vat), money(l.total)] : [];
    return [at + 1, el("span", {}, ...name, ...under.flatMap((text) => [el("br"), text])), l.unit, figures(l.quantity, o.qty_decimals), ...money_];
  };
  const head = [t("Nr. crt."), t("Denumirea bunurilor sau serviciilor"), t("UM"), t("Cantitate"), ...(priced ? [
    ...(c ? [`${t("Preț unitar fără TVA")} (${c.code})`, `${t("Valoare")} (${c.code})`] : []),
    `${t("Preț unitar fără TVA")} (lei)`, `${t("Valoare")} (lei)`, t("Cota TVA"), `${t("TVA")} (lei)`, `${t("Total")} (lei)`] : [])];

  const accounts = [o.iban_3 && `${o.iban_3} ${o.bank_3}`, o.iban_4 && `${o.iban_4} ${o.bank_4}`].filter(Boolean);
  // The accounts and the address for payment stand at the supplier, whoever he is.
  const banks = (p) => (p === data.supplier && o.account ? [line("Cont", o.account)] : [line("IBAN", p.iban), line("Banca", p.bank)]);
  const contacts = (p) => (o.bank ? [...banks(p), ...(p === data.supplier ? accounts.map((a) => line("Cont", a)) : [])] : [])
    .concat([line("Telefon", p.phone), line("E-mail", p.email)]);
  const customer = customerOf(data, o);
  const supplier = data.supplier;
  const person = data.persons.find((p) => p.role === o.person);
  // The letters before a number are its series.
  const [, series, sequence] = /^(\D*[^\d\s-])[\s-]*(\d+)$/.exec(data.number) ?? [];
  const logo = o.logo && o.logo_url ? el("img", { class: "logo", src: o.logo_url, alt: "" }) : null;
  const collected = o.collections && data.collections.length
    ? `${data.title.startsWith("Factur") ? "Încasări" : "Plăți"}: ${data.collections.map((p) => `${lei(p.amount)} la ${roDate(p.date)}${p.number ? `, document ${p.number}` : ""}`).join("; ")}` : "";

  const body = el("div", { class: "invoice" },
    el("div", { class: "top" }, logo, el("div", {},
      el("h1", {}, series ? `${t(data.title)} ${t("seria")} ${series} nr. ${sequence}` : `${t(data.title)} nr. ${data.number}`),
      el("p", {}, [`${t("Data emiterii")}: ${roDate(data.date)}`, data.delivery && `${t("Data livrării")}: ${roDate(data.delivery)}`,
        !note && `${t("Scadență")}: ${roDate(data.due)}`, priced && `${t("Moneda")}: ${c ? c.code : "RON"}`].filter(Boolean).join(" | ")))),
    el("div", { class: "two" },
      party(t("Furnizor"), supplier, contacts(supplier)),
      party(t("Client"), customer, [...contacts(customer), line("Informații", o.client_info && customer.info)],
        data.person && o.cnp ? "CNP" : "CUI / CIF")),
    o.address ? el("p", {}, `${t("Adresa de livrare")}: ${o.address}`) : null,
    table(head, data.lines.map(lineCells)),
    priced ? el("div", { class: "right" },
      table([t("Cota TVA"), `${t("Valoare")} (lei)`, `${t("TVA")} (lei)`], data.vat.map((v) => [`${short(v.rate)}%`, money(v.base), money(v.vat)])),
      el("p", {}, `${t("Valoare")}: ${lei(data.value)} | ${t("TVA")}: ${lei(data.vat_total)}`),
      el("p", { class: "due" }, `${t("Total de plată")}: ${lei(data.total)}`),
      c ? el("p", {}, `${t("Valoare")}: ${money(c.value)} ${c.code} | ${t("TVA")}: ${money(c.vat)} ${c.code} | ${t("Total")}: ${money(c.total)} ${c.code}`) : null,
      c ? el("p", {}, `${t("Curs de schimb")}: 1 ${c.code} = ${short(c.rate, 4)} lei`) : null,
      o.reference_rate && data.ref_rate ? el("p", {}, `Curs de referință: ${short(data.ref_rate, 4)}`) : null) : null,
    o.weight && Number(data.weight) ? el("p", {}, `${t("Greutate totală")}: ${short(data.weight)} kg`) : null,
    ...data.mentions.map((m) => el("p", { class: "mention" }, m)),
    o.header_info ? paragraph(data.notes) : null,
    paragraph(data.invoice_note),
    ...[o.extra_info_1, o.extra_info_2, o.extra_info_3].map((text) => paragraph(text)),
    o.client_balance && data.balance !== null ? el("p", {}, `Sold client la ${roDate(data.date)}: ${lei(data.balance)}`) : null,
    paragraph(collected),
    ...[data.payment_link, o.link].filter(Boolean).map((link) => el("p", { class: "pay-link" }, `Plată online: ${link}`)),
    collectorBars(o, data),
    person ? el("div", {}, el("strong", {}, `${person.role === "Agent" ? "Agent" : "Delegat"}: ${person.name}`),
      line("C.I.", [person.id_series, person.id_number].filter(Boolean).join(" ")), line("Eliberat de", person.id_issuer), line("Mijloc de transport", person.vehicle)) : null,
    o.issuer ? el("p", {}, `${t("Emis de")}: ${o.issuer}`) : null,
    o.receiver ? el("p", {}, `${t("Primitor")}: ${o.receiver}`) : null,
    signatures(t("Semnătura furnizorului"), t("Semnătura de primire")),
    ...(o.receipt ? receiptsOf(data, o) : []));
  for (const td of body.querySelectorAll("td")) if (td.cellIndex > 0 && /^-?[\d\s.,]+%?$/.test(td.textContent)) td.classList.add("num");
  return el("div", { class: o.paper === "A5" ? "paper a5" : "paper" }, body);
}

/* The preprinted form: the values alone, each at its place. */

/** Name, label and place in millimetres from the upper left corner of an A4 form. */
const places = [
  ["supplier", "Furnizor", 12, 12], ["supplier_register", "Reg. Com. furnizor", 12, 18], ["supplier_code", "Cod fiscal furnizor", 12, 23], ["capital", "Capital social", 12, 28],
  ["supplier_address", "Sediu furnizor", 12, 33], ["supplier_county", "Județ furnizor", 12, 38], ["supplier_iban", "IBAN furnizor", 12, 43], ["supplier_bank", "Banca furnizorului", 12, 48],
  ["client", "Client", 120, 12], ["client_register", "Reg. Com. client", 120, 18], ["client_code", "Cod fiscal client", 120, 23], ["client_address", "Sediu client", 120, 33],
  ["client_county", "Județ client", 120, 38], ["client_iban", "IBAN client", 120, 43], ["client_bank", "Banca clientului", 120, 48], ["delivery", "Adresa de livrare", 0, 0],
  ["number", "Numărul", 95, 56], ["date", "Data", 95, 62], ["due", "Scadența", 0, 0], ["rate", "Cota TVA", 150, 72],
  ["delegate", "Delegat", 60, 258], ["id_card", "Serie și număr C.I.", 60, 264], ["issuer", "Emis de", 12, 258], ["receiver", "Primitor", 60, 270],
  ["extra_1", "Informații suplimentare 1", 12, 276], ["extra_2", "Informații suplimentare 2", 12, 281], ["extra_3", "Informații suplimentare 3", 12, 286],
  ["total_value", "Total valoare", 160, 240], ["total_vat", "Total TVA", 184, 240], ["total", "Total de plată", 170, 250],
];
// The table of the lines: its first and last line, the step between them and the columns.
const columns = [["col_n", "Coloana Nr. crt.", 10], ["col_name", "Coloana Denumire", 18], ["col_unit", "Coloana UM", 108], ["col_quantity", "Coloana Cantitate", 120],
  ["col_price", "Coloana Preț", 138], ["col_value", "Coloana Valoare", 160], ["col_vat", "Coloana TVA", 184]];
const rows = [["first_line", "Prima linie (mm de sus)", 86], ["line_step", "Distanța dintre linii", 6], ["last_line", "Ultima linie (mm de sus)", 230]];
const placed = (o) => {
  const kept = o.places ?? {};
  return Object.fromEntries([...places.map(([key, , x, y]) => [key, kept[key] ?? [x, y]]),
    ...columns.map(([key, , x]) => [key, kept[key] ?? [x, 0]]), ...rows.map(([key, , y]) => [key, kept[key] ?? [0, y]])]);
};

function preprintedSheet(data, o) {
  const at = placed(o);
  const customer = customerOf(data, o);
  const person = data.persons.find((p) => p.role === o.person);
  const supplier = data.supplier;
  const rates = data.vat.map((v) => `${short(v.rate)}%`).join(", ");
  const found = {
    supplier: supplier.name, supplier_register: supplier.trade_register, supplier_code: supplier.tax_code, capital: supplier.capital,
    supplier_address: [supplier.address, supplier.city].filter(Boolean).join(", "), supplier_county: supplier.county,
    supplier_iban: o.account || supplier.iban, supplier_bank: o.account ? "" : supplier.bank,
    client: customer.name, client_register: customer.trade_register, client_code: customer.tax_code,
    client_address: [customer.address, customer.city].filter(Boolean).join(", "), client_county: customer.county,
    client_iban: customer.iban, client_bank: customer.bank, delivery: o.address,
    number: data.number, date: roDate(data.date), due: roDate(data.due), rate: rates,
    delegate: person?.name, id_card: person && [person.id_series, person.id_number].filter(Boolean).join(" "), issuer: o.issuer, receiver: o.receiver,
    extra_1: o.extra_info_1, extra_2: o.extra_info_2, extra_3: o.extra_info_3,
    total_value: money(data.value), total_vat: money(data.vat_total), total: money(data.total),
  };
  const value = (name, x, y, text) => {
    const node = el("span", { "data-field": name }, String(text ?? ""));
    // Set through the style object: the security policy refuses a style attribute.
    Object.assign(node.style, { left: `${x}mm`, top: `${y}mm` });
    return node;
  };
  const step = at.line_step[1] || 6;
  const fit = Math.max(1, Math.floor((at.last_line[1] - at.first_line[1]) / step) + 1);
  const pages = Math.max(1, Math.ceil(data.lines.length / fit));
  return el("div", { class: "paper" }, ...Array.from({ length: pages }, (_, page) => {
    const head = places.filter(([key]) => !key.startsWith("total") || page === pages - 1)
      .filter(([key]) => found[key] && (at[key][0] || at[key][1]))
      .map(([key]) => value(key, ...at[key], found[key]));
    const listed = data.lines.slice(page * fit, (page + 1) * fit).flatMap((l, i) => {
      const cells = { col_n: page * fit + i + 1, col_name: l.name, col_unit: l.unit, col_quantity: figures(l.quantity, o.qty_decimals),
        col_price: figures(l.price, o.price_decimals), col_value: money(l.value), col_vat: money(l.vat) };
      return columns.filter(([key]) => at[key][0]).map(([key]) => value(key, at[key][0], at.first_line[1] + i * step, cells[key]));
    });
    return el("div", { class: "preprinted whole" }, ...head, ...listed);
  }));
}

const sheetOf = (data, o) => (o.preprinted ? preprintedSheet(data, o) : invoiceSheet(data, o));
/** Several invoices, or one, each on pages of its own. */
const joined = (nodes) => (nodes.length === 1 ? nodes[0] : el("div", {}, ...nodes.map((node) => el("div", { class: "page" }, node))));

/** The same page with its pictures inside it, for a message: the addresses of this browser
 * mean nothing to who reads it. The copy is made where no picture loads. */
async function forMail(node, o) {
  if (!node.querySelector("img.logo")) return node;
  const blob = await (await fetch(o.logo_url)).blob();
  const data = await new Promise((resolve) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result);
    reader.readAsDataURL(blob);
  });
  const copy = document.implementation.createHTMLDocument().importNode(node, true);
  for (const image of copy.querySelectorAll("img.logo")) image.setAttribute("src", data);
  return copy;
}

const logoPath = () => `/api/companies/${app.firm.code}/goods/images/invoice`;

/* The chosen form and what this browser keeps for itself. */

const kept = () => JSON.parse(localStorage.getItem("libreconta-print") ?? "{}");
const chosenForm = (data) => {
  const note = data.title.startsWith("Aviz");
  return kept()[note ? "note_form" : "form"] ?? fixedForms[note ? 1 : 0];
};
const formNamed = (forms, name) => ({ ...usual, name, ...forms.find((f) => f.name === name) });

/** The person of the delivery, when the invoice has one. */
const firstPerson = (data) => data.persons[0]?.role ?? "";

/** What one print takes from a form when nothing was typed for it. */
const fromForm = (data, form) => ({ ...form, language: form.language || (data.currency ? "both" : "ro"), person: firstPerson(data),
  issuer: form.seller_contact, receiver: form.buyer_contact ? data.persons[0]?.name ?? "" : "", client: { info: data.client_notes },
  account: data.account, address: "", link: kept().link ?? "" });

/** The envelope button of the invoices: with the form last used. */
export async function mailInvoice(document_) {
  const [data, forms] = await Promise.all([book("GET", `/print/invoice/${document_.id}`), book("GET", "/print-forms")]);
  const o = fromForm(data, formNamed(forms, chosenForm(data)));
  o.logo_url = o.logo ? await picture(logoPath()) : null;
  await mailSheet(document_, data, await forMail(invoiceSheet(data, o), o));
}

/** The invoice to the customer's address: through the server, else as a draft. */
async function mailSheet(document_, data, node) {
  if ((await mailState()).smtp) return sendInvoice(document_.id, node);
  await mailDrafts("out", [{ to: data.customer.email, name: data.customer.name, subject: `${data.title} ${data.number} - ${data.supplier.name}`, node }]);
  await book("POST", `/documents/${document_.id}/mark`, { mark: "mailed" });
}

/* The window */

const tabs_ = (list, active, choose) => {
  const bar = tabBar(list, active, choose);
  bar.classList.add("tabs");
  return bar;
};
const checks = (list, form) => list.map(([key, label]) => check(label, key, Boolean(form[key])));
/** Text fields with what the form, or the delegate, gives them. */
const texts = (list, from) => list.map(([key, label]) => field(label, key, from[key]));
const numbered = (number) => {
  const found = /^(.*?)(\d+)$/.exec(number.trim());
  return found && [found[1].replace(/[^\p{L}\p{N}]+$/u, "").toUpperCase(), Number(found[2])];
};

/** The documents of a period and of a range of numbers, of the same kind as the chosen one:
 * invoices, or delivery notes. A bound with a series takes only that series. */
function inRange(list, { from_nr: first, to_nr: last }) {
  const bound = (text) => {
    if (!text) return null;
    const found = numbered(text);
    if (!found) throw new Error(`Numărul „${text}” nu are cifre la sfârșit`);
    return found;
  };
  const [low, high] = [bound(first), bound(last)];
  const within = (number, limit, over) => {
    if (!limit) return true;
    const own = numbered(number);
    return Boolean(own) && (!limit[0] || own[0] === limit[0]) && over * (own[1] - limit[1]) >= 0;
  };
  return list.filter((d) => within(d.number, low, 1) && within(d.number, high, -1))
    .sort((a, b) => a.date.localeCompare(b.date) || (numbered(a.number)?.[1] ?? 0) - (numbered(b.number)?.[1] ?? 0));
}

const MOST = 200;

/** The options of an invoice, then print or e-mail. */
export async function invoiceDialog(document_) {
  const out = document_.direction === "out";
  const [data, forms, { smtp }, counties] = await Promise.all([book("GET", `/print/invoice/${document_.id}`), book("GET", "/print-forms"), mailState(),
    book("GET", "/counties").catch(() => [])]);
  const note = data.title.startsWith("Aviz");
  let current = formNamed(forms, chosenForm(data));
  let logo = await picture(logoPath());
  const names = [...new Set([...fixedForms, ...forms.map((f) => f.name)])];
  const persons = [["", "Fără"], ...data.persons.map((p) => [p.role, `${p.role}: ${p.name}`])];

  /* "Tipărire" */
  const customer = data.customer;
  const localities = el("datalist", { id: "print-localities" });
  const listPlaces = async (county) => {
    const found = county ? await book("GET", `/localities${query({ county })}`).catch(() => []) : [];
    localities.replaceChildren(...found.map((l) => el("option", { value: l.name })));
  };
  const client = el("fieldset", {}, el("legend", {}, "Client (se poate schimba pentru această tipărire)"),
    field("Client", "client_name", customer.name, { readonly: true }),
    field("Reg. Com.", "client_trade_register", customer.trade_register),
    field("CF", "client_tax_code", customer.tax_code),
    field("Județ", "client_county", customer.county, { list: "print-counties", onchange: (e) => listPlaces(e.target.value) }),
    field("Localitate", "client_city", customer.city, { list: "print-localities" }),
    field("Sediu", "client_address", customer.address), field("Cont", "client_iban", customer.iban), field("Banca", "client_bank", customer.bank),
    field("Inf. supl. client", "client_extra", data.client_notes), check("Tipăresc informațiile clientului", "client_info", current.client_info),
    choice("Adresa de livrare", "chosen", [["", "Fără"], ...data.addresses.map((a) => [[a.name, a.address, a.city, a.county, a.postal_code].filter(Boolean).join(", "), `${a.code} ${a.address}`])], ""),
    field("Altă adresă de livrare", "typed"),
    el("datalist", { id: "print-counties" }, ...counties.map((c) => el("option", { value: c.code }, c.name))), localities);
  const printing = el("fieldset", {},
    choice("Hârtie", "paper", [["A5", "A5"], ["A4", "A4"]], current.paper),
    field("Nr. copii", "copies", String(current.copies), { type: "number", min: "1", max: "99" }),
    check("Chitanța cuprinsă pe aceeași pagină cu factura", "receipt", current.receipt),
    choice("Limba", "language", [["ro", "Română"], ["en", "Engleză"], ["both", "Română și engleză"]], current.language || (data.currency ? "both" : "ro")),
    client,
    choice("Delegat", "person", persons, firstPerson(data)),
    ...texts([["seller_contact", "Emis de"], ["receiver", "Primitor"], ["extra_info_1", "Inf. supl. 1"], ["extra_info_2", "Inf. supl. 2"], ["extra_info_3", "Inf. supl. 3"]],
      { ...current, receiver: fromForm(data, current).receiver }),
    data.accounts.length ? choice("Cont bancar pe factură", "account", [["", "Cele din Date societate"], ...data.accounts.map((a) => [a, a])], data.account) : null,
    field("Alt cont bancar (se reține)", "other"),
    field("Link de plată", "link", kept().link ?? ""),
    out ? check("La tipărire salvează și XML-ul facturii", "xml", kept().xml ?? current.name === "Formular PDF") : null);

  /* "Configurare" */
  const picked = el("input", { type: "file", accept: "image/png,image/jpeg", "aria-label": "Imagine pentru factură" });
  const shown = el("img", { class: "logo", alt: "Imaginea de pe factură", hidden: true });
  const showLogo = async () => {
    logo = await picture(logoPath());
    shown.hidden = !logo;
    if (logo) shown.src = logo;
  };
  picked.addEventListener("change", guarded(async () => {
    const [file] = picked.files;
    if (!file) return;
    await api("PUT", logoPath(), file);
    await showLogo();
    form.querySelector("[name=logo]").checked = true;
    say("Imaginea a fost salvată");
  }));
  const setup = el("fieldset", {},
    check("Tipărire fără formular pretipărit", "whole", !current.preprinted),
    ...checks([["logo", "Imagine"]], current), fileField(picked), shown,
    ...checks([["cnp", "Afișează CNP client pentru persoane fizice"], ["header_info", "Informațiile suplimentare din antetul facturii"],
      ["notes", "Informațiile suplimentare din detaliile facturii"], ["codes", "Cod articol/serviciu inclus"], ["serials", "Serie produs inclusă"],
      ["numeric_barcode", "Cod de bare numeric inclus"], ["item_info", "Informațiile suplimentare ale articolului/serviciului"], ["nc", "Cod NC inclus"],
      ["no_values", "Fără tipărirea valorilor (numai la avize)"], ["collections", "Tipărește datele încasării"], ["client_balance", "Tipărește soldul clientului"],
      ["reference_rate", "Tipărește cursul de referință"], ["weight", "Greutatea totală"], ["bank", "Conturile bancare"], ["buyer_contact", "Primitor din delegatul clientului"]],
    { ...current, item_info: current.item_info ?? current.notes }),
    choice("Număr zecimale cantitate", "qty_decimals", ["0", "1", "2", "3"].map((n) => [n, n]), String(current.qty_decimals)),
    choice("Număr zecimale preț unitar", "price_decimals", ["0", "1", "2", "3", "4"].map((n) => [n, n]), String(current.price_decimals)),
    ...texts([["iban_3", "Al treilea cont IBAN"], ["bank_3", "Banca"], ["iban_4", "Al patrulea cont IBAN"], ["bank_4", "Banca"]], current));
  const positions = el("fieldset", {}, el("legend", {}, "Poziții pentru formular pretipărit (mm: stânga;sus; 0;0 nu se tipărește)"),
    ...places.map(([key, label]) => field(label, `place_${key}`, placed(current)[key].join(";"))),
    ...columns.map(([key, label]) => field(`${label} (mm de la stânga)`, `place_${key}`, String(placed(current)[key][0]))),
    ...rows.map(([key, label]) => field(label, `place_${key}`, String(placed(current)[key][1]))));
  const saveAs = el("fieldset", {}, field("Denumirea formularului", "new_form"), button("Salvez formularul", async () => {
    const name = values(form).new_form || current.name;
    await book("PUT", "/print-forms", { ...formOf(values(form)), name });
    say(`Formularul ${name} a fost salvat`);
    await reload(name);
  }));
  const configured = el("div", { class: "wide" });
  const configure = el("div", { class: "wide" }, configured, setup, positions, saveAs);
  const configureTab = (active) => {
    setup.hidden = active !== "setup";
    positions.hidden = active !== "places";
    configured.replaceChildren(tabs_([["setup", "Setări factură"], ["places", "Poziții formular pretipărit"]], active, configureTab));
  };

  /* "Mai multe" */
  const links = await linkBar(document_, data);
  const more = el("fieldset", {},
    el("p", { class: "note wide" }, "Completați o perioadă sau numere pentru a tipări deodată toate facturile alese."),
    field("De la", "from", "", { type: "date" }), field("Până la", "until", "", { type: "date" }), field("De la nr.", "from_nr"), field("La nr.", "to_nr"),
    check("Cod de bare (Code 128)", "barcode", current.barcode), field("Cod de identificare al companiei", "company_code", current.company_code, { maxlength: 10 }),
    links ? el("div", { class: "wide" }, el("strong", {}, "Operator plăți online"), links) : null);

  const tabs = el("div", { class: "wide" });
  const parts = { print: printing, setup: configure, more };
  const show = (active) => {
    for (const [key, part] of Object.entries(parts)) part.hidden = key !== active;
    tabs.replaceChildren(tabs_([["print", "Tipărire"], ["setup", "Configurare"], ["more", "Mai multe"]], active, show));
  };
  const pick = choice("Formular", "form_name", names.map((n) => [n, n]), current.name);
  pick.querySelector("select").addEventListener("change", (e) => reload(e.target.value));
  const form = el("form", { class: "form" }, pick, tabs, printing, configure, more);
  form.addEventListener("submit", (e) => e.preventDefault());

  /** The form as the window has it. */
  function formOf(v) {
    const flags = ["codes", "notes", "weight", "bank", "serials", "reference_rate", "client_info", "header_info", "client_balance", "collections",
      "buyer_contact", "receipt", "logo", "cnp", "item_info", "numeric_barcode", "nc", "no_values", "barcode"];
    const typed = ["language", "seller_contact", "extra_info_1", "extra_info_2", "extra_info_3", "iban_3", "bank_3", "iban_4", "bank_4", "paper", "company_code"];
    const pairs = Object.entries(v).filter(([key]) => key.startsWith("place_")).map(([key, text]) => {
      const name = key.slice(6);
      const numbers = text.split(";").map((n) => Math.max(0, Math.round(Number(n.trim().replace(",", ".")) || 0)));
      if (columns.some(([c]) => c === name)) return [name, [numbers[0], 0]];
      return [name, rows.some(([r]) => r === name) ? [0, numbers[0]] : [numbers[0], numbers[1] ?? 0]];
    });
    // A place that was not changed is not stored.
    const standard = placed(usual);
    const changed = pairs.filter(([name, place]) => place.join() !== standard[name].join());
    return { name: current.name, ...Object.fromEntries(flags.map((key) => [key, v[key]])), ...Object.fromEntries(typed.map((key) => [key, v[key]])),
      copies: Math.min(99, Math.max(1, Math.trunc(Number(v.copies)) || 1)), qty_decimals: Number(v.qty_decimals), price_decimals: Number(v.price_decimals),
      preprinted: !v.whole, places: Object.fromEntries(changed) };
  }

  /** What is printed: the form, and what was typed for this print only. */
  const options = (v) => ({ ...formOf(v), person: v.person, issuer: v.seller_contact, receiver: v.receiver, address: v.typed || v.chosen, link: v.link,
    account: v.other || v.account || "", logo_url: logo,
    client: { trade_register: v.client_trade_register, tax_code: v.client_tax_code, county: v.client_county, city: v.client_city,
      address: v.client_address, iban: v.client_iban, bank: v.client_bank, info: v.client_extra } });

  /** Keeps the choices of this print: the form on the server, when the user may change it. */
  async function keep(v, o) {
    localStorage.setItem("libreconta-print", JSON.stringify({ ...kept(), [note ? "note_form" : "form"]: current.name, link: v.link, ...(out && { xml: v.xml }) }));
    if (o.account !== data.account) {
      await book("PUT", `/documents/${document_.id}/print-account`, { account: o.account });
      data.account = o.account;
    }
    try {
      await book("PUT", "/print-forms", formOf(v));
    } catch (error) {
      if (!error.message.startsWith("Nu aveți dreptul")) throw error;
    }
  }

  /** The invoices of the range of "Mai multe", or the chosen one. */
  async function wanted(v) {
    if (![v.from, v.until, v.from_nr, v.to_nr].some(Boolean)) return [data];
    const list = await book("GET", `/documents${query({ direction: document_.direction, ...(v.from && { from: v.from }), ...(v.until && { to: v.until }) })}`);
    const same = list.filter((d) => (d.type === "A") === note && (out || d.type === "L"));
    const chosen = inRange(same, v);
    if (!chosen.length) throw new Error("Nicio factură nu corespunde criteriilor");
    if (chosen.length > MOST) throw new Error(`Sunt ${chosen.length} facturi: alegeți cel mult ${MOST} deodată`);
    if (chosen.length > 1 && !(await ask(`Tipăresc ${chosen.length} facturi?`, true))) return [];
    return Promise.all(chosen.map((d) => (d.id === document_.id ? data : book("GET", `/print/invoice/${d.id}`))));
  }

  /** The question of the reference program for a receipt of an invoice that no cash was collected for. */
  async function blankReceipt(invoices) {
    if (invoices.every((i) => i.receipts.length)) return true;
    return ask("La această factură nu s-a înregistrat nicio încasare în numerar. Tipăresc chitanța fără sume?");
  }

  const print = async () => {
    const v = values(form);
    const o = options(v);
    const invoices = await wanted(v);
    if (!invoices.length) return;
    if (o.receipt && !o.preprinted) {
      const answer = await blankReceipt(invoices);
      if (answer === null) return;
      o.receipt = answer;
    }
    await keep(v, o);
    // The data typed for the client belong to the chosen invoice alone.
    const sheets = invoices.map((i) => sheetOf(i, i === data ? o : { ...o, client: {}, person: o.person && firstPerson(i),
      receiver: o.buyer_contact ? i.persons[0]?.name ?? "" : "", address: "", account: i.account }));
    if (v.xml && invoices.length === 1) await xml();
    dialog.close();
    printWith({ paper: o.paper, copies: o.copies }, joined(sheets));
  };
  const receipts = async () => {
    const v = values(form);
    const o = options(v);
    if (!data.receipts.length && !(await blankReceipt([data]))) return;
    await keep(v, o);
    dialog.close();
    printWith({}, el("div", { class: "paper" }, ...receiptsOf(data, o)));
  };
  const xml = () => saveFile(`/api/companies/${app.firm.code}/exports/invoices?id=${document_.id}`);

  async function reload(name) {
    localStorage.setItem("libreconta-print", JSON.stringify({ ...kept(), [note ? "note_form" : "form"]: name }));
    dialog.close();
    await invoiceDialog(document_);
  }

  show("print");
  configureTab("setup");
  const dialog = window_(`Tipărire ${data.title.toLocaleLowerCase("ro")} ${data.number}`, form,
    el("div", { class: "bar" },
      button("_Accept", print, { class: "main" }),
      button("Chitanță...", receipts),
      button(smtp ? "Trimit pe e-mail" : "Mesaj e-mail (ciornă)", async () => {
        const v = values(form);
        const o = { ...options(v), receipt: false, preprinted: false };
        await keep(v, o);
        await mailSheet(document_, data, await forMail(invoiceSheet(data, o), o));
        dialog.close();
      }),
      out ? button("XML", xml) : null,
      button("_Renunț", () => dialog.close())));
  dialog.classList.add("broad");
  await Promise.all([showLogo(), listPlaces(customer.county)]);
}
