// The printed documents of partners, cash and bank. The server gathers what the law asks for;
// here it is laid out and printed with `printSheet`. Invoices are in `invoice-print.js`.
import { panel as window_ } from "./common.js";
import { printSheet, table } from "./panel.js";
import { app, book, button, cents, el, field, iso, money, query, roDate, saveFile, say, short } from "./ui.js";

const fromCents = (value) => (value / 100).toFixed(2);
const lei = (value) => `${money(value)} lei`;
const total = (rows, read) => fromCents(rows.reduce((s, r) => s + cents(read(r)), 0));
const line = (label, value) => (value ? el("div", {}, `${label}: ${value}`) : null);

/** The name and data of one side of a document. */
export function party(title, p, extra = [], code = "CUI / CIF") {
  return el("div", { class: "party" }, el("h2", {}, title), el("strong", {}, p.name),
    line(code, p.tax_code), line("Nr. Reg. Com.", p.trade_register), line("Capital social", p.capital),
    line("Adresa", [p.address, p.city, p.county].filter(Boolean).join(", ")), ...extra);
}
const bankLines = (p) => [line("IBAN", p.iban), line("Banca", p.bank)];
const unit = (company) => el("div", { class: "unit" }, el("strong", {}, company.name),
  line("CUI", company.tax_code), line("Nr. Reg. Com.", company.trade_register),
  line("Adresa", [company.address, company.city, company.county].filter(Boolean).join(", ")));
export const signatures = (...names) => el("div", { class: "signs" }, ...names.map((n) => el("div", {}, n, el("div", { class: "sign" }))));
const paper = (...content) => el("div", { class: "paper" }, ...content.filter(Boolean));
/** The company's tax code as it prints: a VAT payer's has RO in front. */
export const ownCode = () => `${app.settings.vat === "none" ? "" : "RO"}${app.firm.tax_code}`;

/** Saves a binary answer of the server as a file. */
const postForFile = (path, body, name) =>
  saveFile(`/api/companies/${app.firm.code}${path}`, name, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });

/**
 * Mail drafts in one archive, for a company without a mail server: each draft opens as
 * unsent in the mail client.
 */
export async function mailDrafts(direction, messages) {
  const without = messages.filter((m) => !m.to);
  const drafts = messages.filter((m) => m.to).map((m) => ({ name: m.name, from: app.options.email, to: m.to, subject: m.subject, html: m.node.outerHTML }));
  await postForFile(`/mail-drafts/${direction}`, { drafts }, "mesaje.zip");
  say(`Mesaje pregătite: ${drafts.length}.${without.length ? ` Fără adresă de e-mail: ${without.map((m) => m.name).join(", ")}` : ""}`);
}

/* Cash and bank documents */

export const settlesText = (d) => (d.settles.length ? `Contravaloarea facturii ${d.settles.join(", ")}` : d.explanation);
const sumOf = (d) => `${money(d.amount)} ${d.currency || "lei"}`;
/** The person of a disposition: the typed explanation, or the partner of an automatic one. */
export const payee = (d) => (/^(Încas|Achit)\./.test(d.explanation) && d.partner ? d.partner.name : d.explanation);

/** Chitanța, cod 14-4-1: one slip, with what was typed about the payer. Without a sum the
 * places for the number, the day and the money stay empty. */
export function receiptSlip(d, from, ...under) {
  return el("div", { class: "slip framed" }, unit(d.company), ...bankLines(d.company),
    el("h1", {}, `Chitanța nr. ${from.number || "______"} din ${d.date ? roDate(d.date) : "__________"}`),
    el("p", {}, `Am primit de la: ${from.name}`),
    el("p", {}, [from.tax_code && `CUI / CNP: ${from.tax_code}`, from.trade_register && `Nr. Reg. Com.: ${from.trade_register}`, [from.address, from.city, from.county].filter(Boolean).join(", ")].filter(Boolean).join(" | ")),
    el("p", {}, d.amount ? `Suma de ${sumOf(d)}, adică ${d.words}.` : "Suma de ______________, adică ______________________________."),
    el("p", {}, `Reprezentând: ${from.what}`),
    ...[from.note_1, from.note_2].filter(Boolean).map((note) => el("p", {}, note)),
    signatures("Casier"), ...under);
}

/** The receipt of a line of the cash register, in two copies. */
export function receiptSheet(d, from) {
  return paper(...[1, 2].map((n) => receiptSlip(d, from, el("small", {}, `Exemplarul ${n}`))));
}

/** Dispoziția de plată / încasare către casierie, cod 14-4-4. */
export function dispositionSheet(d, extra) {
  const what = d.incoming ? "încasare" : "plată";
  return paper(unit(d.company),
    el("h1", {}, `Dispoziție de ${what} către casierie nr. ${d.number || "______"} din ${roDate(d.date)}`),
    el("p", {}, `Numele și prenumele: ${extra.name || payee(d)}`),
    el("p", {}, `Funcția (calitatea): ${extra.function || "______________________"}`),
    el("p", {}, `Suma: ${sumOf(d)}, adică ${d.words}`),
    el("p", {}, `Scopul ${d.incoming ? "încasării" : "plății"}: ${extra.purpose || (d.settles.length ? settlesText(d) : "______________________")}`),
    signatures("Conducătorul unității", "Viza de control financiar-preventiv", "Compartiment financiar-contabil"),
    d.incoming ? null : el("div", {}, el("h2", {}, "Date privind beneficiarul sumei"),
      el("p", {}, `Actul de identitate ${extra.card || "______"} seria ${extra.series || "______"} nr. ${extra.card_number || "__________"}`),
      el("p", {}, "Am primit suma de ______________ Data ________ Semnătura ______________")),
    el("p", {}, `Casier: ${d.incoming ? "am încasat" : "am plătit"} suma de ______________ Data ________ Semnătura ______________`));
}

/** A payment order with the data that a bank asks for. */
export function paymentOrderSheet(d, own, extra) {
  const to = d.partner;
  return paper(el("h1", {}, `Ordin de plată nr. ${extra.number || d.number || "______"} din ${roDate(d.date)}`),
    el("div", { class: "two" },
      party("Plătitor", { ...d.company, ...own }, bankLines(own)),
      party("Beneficiar", to ?? { name: d.explanation }, to ? bankLines(to) : [])),
    el("p", { class: "due" }, `Suma: ${sumOf(d)}`),
    el("p", {}, `Adică: ${d.words}`),
    el("p", {}, `Reprezentând: ${extra.details || settlesText(d)}`),
    line("Cod BIC plătitor", extra.payer_bic), line("Cod BIC beneficiar", extra.payee_bic),
    line("Nr. de evidență a plății", extra.evidence),
    line("Tipul transferului", extra.urgent === "yes" ? "URGENT" : "NORMAL"),
    signatures("Semnătura plătitorului", "Data primirii de către bancă"));
}

/* Chitanța on a preprinted form: only the values, each at its place on the paper. */

/** Field, label and place in millimetres from the upper left corner of a form of 148 × 105. */
export const receiptPlaces = [["number", "Numărul", 105, 10], ["date", "Data", 105, 18], ["from", "De la", 35, 35], ["tax_code", "CUI / CNP", 35, 42], ["address", "Adresa", 35, 49],
  ["sum", "Suma în cifre", 30, 60], ["words", "Suma în litere", 30, 68], ["what", "Reprezentând", 35, 80]];

export function preprintedReceipt(d, layout) {
  const from = d.partner;
  const found = {
    number: layout.numbered ? d.number : "", date: layout.numbered ? roDate(d.date) : "",
    from: from?.name ?? d.explanation, tax_code: from?.tax_code ?? "", address: from ? [from.address, from.city, from.county].filter(Boolean).join(", ") : "",
    sum: sumOf(d), words: d.words, what: settlesText(d),
  };
  return el("div", { class: "preprinted" }, ...receiptPlaces.map(([key]) => {
    const [x, y] = layout.places[key];
    const value = el("span", { "data-field": key }, found[key]);
    // Set through the style object: the security policy refuses a style attribute.
    Object.assign(value.style, { left: `${x + layout.dx}mm`, top: `${y + layout.dy}mm` });
    return value;
  }));
}

/** A note for cash that moves between two cash desks, in three copies. */
export function transferSheet(d, extra) {
  const [from, to] = d.incoming ? [d.other, d.account] : [d.account, d.other];
  const name = (symbol) => `${symbol} ${app.accounts.find((a) => a.symbol === symbol)?.name ?? ""}`;
  const copy = () => el("div", { class: "slip framed" }, unit(d.company), el("h1", {}, `Notă de transfer numerar nr. ${d.number || "______"} din ${roDate(d.date)}`),
    el("p", {}, `De la: ${name(from)}`), el("p", {}, `Către: ${name(to)}`),
    el("p", {}, `Suma: ${sumOf(d)}, adică ${d.words}`),
    el("p", {}, `Explicație: ${extra.purpose || d.explanation}`),
    extra.delegate ? el("p", {}, `Delegat: ${extra.delegate}`) : null,
    signatures("Am predat", "Delegat", "Am primit"));
  return paper(copy(), copy(), copy());
}

/** A loan of a person to the company: Codul civil art. 2158 and following. */
export function loanSheet(d, c) {
  const [last, first, position] = d.representative;
  const administrator = `${last} ${first}`.trim() || "______________________";
  const clause = (title, text) => [el("h2", {}, title), el("p", {}, text)];
  // The day by which the loan is due: so many months after it was given.
  const [year, month, day] = d.date.split("-").map(Number);
  const due = Number(c.months) ? roDate(iso(new Date(year, month - 1 + Number(c.months), day))) : "";
  return paper(el("h1", {}, `Contract de creditare a societății nr. ${c.number || "____"} din ${roDate(d.date)}`),
    ...clause("1. Părțile",
      `Creditor: ${c.name}, CNP ${c.cnp || "_____________"}, act de identitate ${c.card || "__________"}, cu domiciliul în ${c.address || "______________________"}${c.position ? `, în calitate de ${c.position}` : ""}. ` +
      `Împrumutat: ${d.company.name}, CUI ${d.company.tax_code}, Nr. Reg. Com. ${d.company.trade_register || "________"}, cu sediul în ${[d.company.address, d.company.city, d.company.county].filter(Boolean).join(", ")}, ` +
      `reprezentată de ${administrator}, ${position || "administrator"}.`),
    ...clause("2. Obiectul",
      `Creditorul dă societății cu împrumut suma de ${sumOf(d)}, adică ${d.words}, ${d.account.startsWith("53") ? "depusă în casieria societății" : "virată în contul bancar al societății"} la data de ${roDate(d.date)}.`),
    ...clause("3. Durata", due ? `Împrumutul se acordă pe ${c.months} luni și se restituie până la data de ${due}.` : "Împrumutul se restituie la cererea creditorului, în limita disponibilităților societății."),
    ...clause("4. Dobânda", Number(c.interest) ? `Se datorează o dobândă de ${c.interest}% pe an, plătită odată cu restituirea.` : "Împrumutul este fără dobândă."),
    ...clause("5. Restituirea", "Restituirea se face în numerar sau prin virament, cu respectarea limitelor legale ale plăților în numerar."),
    ...clause("6. Dispoziții finale", "Prezentul contract se completează cu prevederile Codului civil privind împrumutul de consumație (art. 2158 și următoarele). S-a încheiat în două exemplare, câte unul pentru fiecare parte."),
    signatures("Creditor", "Împrumutat"));
}

/** Registrul de casă (cod 14-4-7A) and the same page for the bank and settlements. */
export function registerSheet(account, data, days, texts) {
  const name = app.accounts.find((a) => a.symbol === account)?.name ?? "";
  const cash = account.startsWith("53");
  return paper(...days.map((day, at) => {
    const lines = data.lines.filter((l) => l.date === day.date);
    return el("div", { class: texts.pages && at + 1 < days.length ? "page" : "" },
      el("div", { class: "unit" }, el("strong", {}, app.firm.name), line("CUI", ownCode())),
      el("h1", {}, `${texts.title} din ${roDate(day.date)} - ${account} ${name}`),
      table(["Nr. crt.", cash ? "Nr. act casă" : "Nr. document", "Explicații", "Încasări", "Plăți", "Cont corespondent"], [
        ["", "", "Sold ziua precedentă", money(day.opening), "", ""],
        ...lines.map((l, n) => [n + 1, l.document, l.explanation, l.debit === account ? money(l.amount) : "", l.credit === account ? money(l.amount) : "", l.debit === account ? l.credit : l.debit]),
        ["", "", "Total zi", money(day.receipts), money(day.payments), ""],
        ["", "", "Sold final", money(day.closing), "", ""]]),
      signatures(texts.first, texts.second));
  }));
}

const inCurrencyOf = (day) => (key) => day.currencies.map((c) => `${money(c[key])} ${c.currency}`).join("; ");
const lineInCurrency = (l) => (l.fx ? `${money(l.fx.amount)} ${l.fx.currency}` : "");

/** The day pages of a register in currency: each sum in currency and in lei. */
export function currencyRegisterSheet(title, account, data, days) {
  const name = app.accounts.find((a) => a.symbol === account)?.name ?? "";
  return paper(...days.map((day, at) => {
    const balance = inCurrencyOf(day);
    const lines = data.lines.filter((l) => l.date === day.date);
    const side = (l, account_) => (l[account_] === account ? [lineInCurrency(l), money(l.amount)] : ["", ""]);
    return el("div", { class: at + 1 < days.length ? "page" : "" },
      el("div", { class: "unit" }, el("strong", {}, app.firm.name), line("CUI", ownCode())),
      el("h1", {}, `${title} din ${roDate(day.date)} - ${account} ${name}`),
      table(["Nr. crt.", "Nr. document", "Explicații", "Curs", "Încasări valută", "Încasări lei", "Plăți valută", "Plăți lei"], [
        ["", "", "Sold ziua precedentă", "", balance("opening"), money(day.opening), "", ""],
        ...lines.map((l, n) => [n + 1, l.document, l.explanation, l.fx ? short(l.fx.rate, 4) : "", ...side(l, "debit"), ...side(l, "credit")]),
        ["", "", "Total zi", "", balance("receipts"), money(day.receipts), balance("payments"), money(day.payments)],
        ["", "", "Sold final", "", balance("closing"), money(day.closing), "", ""]]),
      signatures(account.startsWith("53") ? "Casier" : "Întocmit", "Compartiment financiar-contabil"));
  }));
}

/** Banknotes and coins of the leu, in bani. */
const notes = [50000, 20000, 10000, 5000, 2000, 1000, 500, 100, 50, 10, 5, 1];

/** A count of the cash, against the balance of the day. */
export function cashCount(account, day) {
  const inputs = notes.map((value) => el("input", { type: "number", min: "0", step: "1", "aria-label": `Bucăți ${fromCents(value)}`, inputmode: "numeric", size: "6" }));
  // The counts are proposed from the balance of the day, largest notes first.
  let rest = Math.max(0, cents(day.closing));
  for (const [at, value] of notes.entries()) {
    if (rest >= value) inputs[at].value = String(Math.floor(rest / value));
    rest %= value;
  }
  const number = field("Nr.", "number", "");
  const note = field("Mențiuni", "note", "");
  const summary = el("p", { class: "due" });
  const counted = () => notes.reduce((s, value, at) => s + value * Math.max(0, Math.trunc(Number(inputs[at].value) || 0)), 0);
  const update = () => {
    const difference = counted() - cents(day.closing);
    summary.textContent = `Numerar numărat: ${lei(fromCents(counted()))} | Sold registru: ${lei(day.closing)} | Diferență: ${lei(fromCents(difference))}`;
  };
  for (const input of inputs) input.addEventListener("input", update);
  update();
  const typedIn = (label) => label.querySelector("input").value.trim();
  const sheet = () => paper(el("div", { class: "unit" }, el("strong", {}, app.firm.name), line("CUI", ownCode())),
    el("h1", {}, `Monetar ${typedIn(number) ? `nr. ${typedIn(number)} ` : ""}din ${roDate(day.date)} - ${account}`),
    typedIn(note) ? el("p", {}, typedIn(note)) : null,
    table(["Valoare (lei)", "Bucăți", "Total (lei)"], notes.flatMap((value, at) => {
      const count = Math.trunc(Number(inputs[at].value) || 0);
      return count > 0 ? [[money(fromCents(value)), count, money(fromCents(value * count))]] : [];
    })),
    el("p", { class: "due" }, summary.textContent), signatures("Casier predător", "Responsabil", "Casier primitor"));
  const dialog = window_(`Monetar ${roDate(day.date)}`,
    el("div", { class: "bar" }, number, note),
    table(["Valoare (lei)", "Bucăți"], notes.map((value, at) => [money(fromCents(value)), inputs[at]])),
    summary,
    el("div", { class: "bar" },
      button("_Tipărire", () => { const node = sheet(); dialog.close(); printSheet(node); }, { class: "main" }),
      button("Închid", () => dialog.close())));
  inputs[0].focus();
}

/* Partner statements */

const reportTitles = { unpaid: "Facturi neachitate", invoices: "Facturi și încasările / plățile lor", payments: "Încasări / plăți și facturile stinse" };
const strong = (value) => el("strong", {}, value);
const summedUp = (rows, keys) => keys.map((key) => strong(money(total(rows, (r) => r[key]))));
const invoiceFigures = ["initial", "invoiced", "paid", "open"];

/** The invoices of one partner; with `links` also the payments under each of them. */
function invoiceRows(partner, kind, direction) {
  const head = ["Data", "Scadent", "Nr. document", "ID SPV", "Neachitat inițial", "Total", direction === "in" ? "Plăți" : "Încasări", "Neachitat final"];
  const paid = direction === "in" ? "Plată" : "Încasare";
  const rows = partner.rows.flatMap((r) => [
    [roDate(r.date), r.due ? roDate(r.due) : "", r.number, r.spv, ...invoiceFigures.map((key) => money(r[key]))],
    ...(kind === "invoices" ? r.links.map((l) => ["", "", `${paid}: ${roDate(l.date)}, nr. ${l.number}`, l.explanation, "", "", money(l.amount), ""]) : []),
  ]);
  return table(head, [...rows, [strong(`Total la ${partner.card.name}`), "", "", "", ...summedUp(partner.rows, invoiceFigures)]]);
}

/** The payments of one partner, each with the invoices that it settles. */
function paymentRows(partner, direction) {
  const head = ["Data", "Nr. document", "Cont", "Explicație", direction === "in" ? "Plăți" : "Încasări"];
  const rows = partner.rows.flatMap((r) => [
    [roDate(r.date), r.number, r.account ?? "", r.explanation, money(r.total)],
    ...r.links.map((l) => ["", `Factura ${l.number} / ${roDate(l.date)}`, l.account ?? "", `scadentă ${roDate(l.due)}, ${l.days} zile întârziere, total ${money(l.total)}, stins ${money(l.amount)}`, ""]),
    ...(Number(r.open) ? [["", "Nerepartizat", "", "", money(r.open)]] : []),
  ]);
  return table(head, [...rows, [strong(`Total la ${partner.card.name}`), "", "", "", strong(money(partner.total))]]);
}

/** One statement report of one or more partners. */
export function reportSheet(data, kind, from, to, currency, direction) {
  const unitName = currency || "lei";
  const invoices = kind !== "payments";
  const general = invoices ? data.partners.flatMap((p) => p.rows) : data.partners;
  return paper(el("h1", {}, reportTitles[kind]),
    el("p", {}, `${[data.company.name, data.company.tax_code && `c.f. ${data.company.tax_code}`, data.company.trade_register && `r.c. ${data.company.trade_register}`].filter(Boolean).join(" ")} | ${roDate(from)} - ${roDate(to)} | sume în ${unitName}`),
    ...data.partners.flatMap((p) => [
      el("h2", {}, `${p.code} ${p.card.name}${p.card.tax_code ? `, CUI ${p.card.tax_code}` : ""}`),
      invoices ? invoiceRows(p, kind, direction) : paymentRows(p, direction),
      p.account ? el("p", {}, `Cont ${p.account}${p.balance === null ? "" : ` | Sold contabil: ${money(p.balance)}`}`) : null]),
    el("p", { class: "due" }, invoices
      ? `Total general: neachitat inițial ${money(total(general, (r) => r.initial))}, total ${money(total(general, (r) => r.invoiced))}, ${direction === "in" ? "plăți" : "încasări"} ${money(total(general, (r) => r.paid))}, neachitat final ${money(total(general, (r) => r.open))} ${unitName}`
      : `Total general: ${money(total(general, (p) => p.total))} ${unitName}`));
}

/** Extrasul de cont, cod 14-6-3: the balance that the partner is asked to confirm. */
export function confirmationSheet(data, to, currency, texts) {
  return paper(...data.partners.map((p, at) => el("div", { class: at + 1 < data.partners.length ? "page" : "" },
    unit(data.company), ...bankLines(data.company),
    el("h1", {}, texts.title),
    party("Către", p.card),
    el("p", {}, `Vă comunicăm că în evidența noastră contabilă, la data de ${roDate(to)}, figurează următoarele documente nedecontate:`),
    table(["Document", "Data", "Scadent", "Valoare", "Nedecontat"], p.rows.map((r) => [r.number, roDate(r.date), r.due ? roDate(r.due) : "", money(r.total), money(r.open)])),
    el("p", { class: "due" }, `Sold: ${money(p.open)} ${currency || "lei"}`),
    el("p", {}, `Adică: ${p.words}`),
    el("p", {}, "Vă rugăm să ne restituiți un exemplar în termen de 5 zile, semnat, cu confirmarea soldului sau cu obiecțiunile dumneavoastră."),
    signatures(texts.first, texts.second),
    el("h2", {}, "Răspunsul partenerului"),
    el("p", {}, "Confirmăm soldul de mai sus: ______   Nu confirmăm soldul, din următoarele motive: ______________________________"),
    signatures("Conducătorul unității", "Conducătorul compartimentului financiar-contabil"))));
}

export const report = (direction, kind, from, to, currency, partner) =>
  book("GET", `/print/statement/${direction}${query({ kind, from, to, ...(currency && { currency }), ...(partner && { partner }) })}`);
