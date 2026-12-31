// Declaration D406 (SAF-T), as the reference program lays it out: the general data, the lists, the journal
// and the documents, with the problems to settle and the XML file.
import { panel } from "./common.js";
import { declared } from "./declarations.js";
import { declarationButtons } from "./files.js";
import { tabBar } from "./panel.js";
import { amount, app, ask, book, button, call, cents, check, choice, counted, date, el, field, flag, grid, guarded, money, open, query, quickSearch, say, show, text, textFile, values } from "./ui.js";

const declarations = [["L", "Declarație lunară"], ["T", "Declarație trimestrială"], ["NL", "Nerezidenți, declarație lunară"], ["NT", "Nerezidenți, declarație trimestrială"], ["A", "Declarație anuală (Active)"], ["C", "Declarație la cerere (Stocuri)"]];
const statuses = [["", "Din configurarea societății"], ["100010", "Înregistrat în scopuri de TVA"], ["100020", "Scutit (întreprindere mică)"], ["100030", "Cod de TVA anulat din oficiu"], ["100040", "Plătitor cu TVA la încasare"], ["100050", "Persoană neimpozabilă"]];
const pages = [["general", "Informații generale"], ["master", "Nomenclatoare"], ["journal", "Registru jurnal"], ["documents", "Documente contabile"]];
const lists = [["accounts", "Plan de conturi"], ["customers", "Clienți"], ["suppliers", "Furnizori"], ["products", "Produse și UM"], ["stock", "Stocuri"], ["assets", "Active"]];
const sources = [["sales", "Facturi vânzare"], ["purchases", "Facturi achiziție"], ["payments", "Plăți / Încasări"], ["movements", "Mișcări de stoc"], ["assetMovements", "Tranzacții cu active"]];
const state = () => (app.saft ||= { declaration: "L", month: declared(), test: false, vat_status: "", tab: "general", list: "accounts", source: "sales", side: "", data: null });
const redraw = () => open("saft");
const request = () => ({ declaration: state().declaration, month: state().month, test: state().test, vat_status: state().vat_status });
const load = async () => { state().data = await book("GET", `/saft${query(request())}`); };
const num = (title, key) => amount(title, (r) => r[key]);
const plain = (title, show) => ({ title, show });
const lei = (value) => (value / 100).toFixed(2);
/** A balance has one side: debit when it is positive. */
const side = (title, key, credit) => amount(title, (r) => (credit === r[key].startsWith("-") ? r[key].replace("-", "") : "0"));

let codes = null;
async function codeList() {
  codes ??= await book("GET", "/saft/codes");
  return el("datalist", { id: "tax-codes" }, ...codes.map((c) => el("option", { value: c.code }, `${c.group}: ${c.name}`.slice(0, 160))));
}
const codeInput = (label, props = {}) => el("input", { list: "tax-codes", size: "8", "aria-label": label, placeholder: "cod", ...props });
const choose = async (path, body, done = "Codul a fost salvat") => {
  await book("PUT", path, body);
  await load();
  await redraw();
  say(done);
};

// Kept by company, so that a redraw of the screen does not wait for the server again.
const kept = {};
/** The accounting type, the VAT regime of the configuration and the representative. */
const basics = async () => (kept[app.firm.code] ??= await book("GET", "/saft/basis"));

const contactFields = [["last_name", "Nume"], ["first_name", "Prenume"], ["function", "Funcție"], ["phone", "Telefon"], ["email", "Email"], ["site", "Site"]];
async function saveContact(changes) {
  const known = await basics();
  await book("PUT", "/declarations/saft/-", changes);
  Object.assign(known.contact, changes);
}

async function general(s) {
  const known = await basics();
  const own = statuses.find(([k]) => k === known.vat_status)?.[1] ?? known.vat_status;
  const head = el("form", { class: "form stacked" }, choice("Tip declarație", "declaration", declarations, s.declaration),
    choice("Tip contabilitate", "basis", known.bases.map(([code, name]) => [code, `${code} - ${name}`]), known.basis),
    choice("Regim TVA", "vat_status", statuses.map(([code, name]) => [code, code ? name : `${name}: ${own}`]), s.vat_status),
    check("Fișier de test D406T", "test", s.test));
  head.addEventListener("change", guarded(async ({ target }) => {
    if (target.name === "basis") {
      await book("PUT", "/saft/basis", { basis: target.value });
      known.basis = target.value;
      return say("Tipul de contabilitate a fost salvat");
    }
    s[target.name] = target.type === "checkbox" ? target.checked : target.value;
    s.data = null;
    await redraw();
  }));
  const contact = el("form", { class: "form stacked" }, ...contactFields.map(([key, label]) => field(label, key, known.contact[key])));
  contact.addEventListener("change", guarded(async ({ target }) => {
    await saveContact({ [target.name]: target.value.trim() });
    s.data = null;
    say("Datele reprezentantului au fost salvate");
  }));
  for (const node of [head, contact]) node.addEventListener("submit", (e) => e.preventDefault());
  return [head, el("h2", {}, "Reprezentant"), contact,
    // There is no button to save: what is kept, and when, is said.
    el("p", { class: "note kept" }, "Tipul de contabilitate și datele reprezentantului se salvează imediat ce le schimbați. Tipul declarației, regimul TVA și bifa de test sunt numai pentru fișierul pe care îl generați acum."),
    el("p", { class: "note" }, "O declarație rectificativă se depune cu același tip și aceeași perioadă și înlocuiește fișierul anterior.")];
}

/** Asks in one window for what the file cannot be without. Gives false when the user gives up. */
async function completed() {
  const { contact } = await basics();
  const missing = contactFields.filter(([key]) => ["last_name", "first_name", "phone"].includes(key) && !contact[key]);
  const noCity = !(app.firm.city ?? "").trim();
  if (!missing.length && !noCity) return true;
  return new Promise((resolve) => {
    let answer = false;
    const form = el("form", { class: "form" }, ...missing.map(([key, label]) => field(`${label} (reprezentant)`, key)), ...(noCity ? [field("Localitatea societății", "city")] : []),
      ...(contact.email ? [] : [field("Email (opțional)", "email")]));
    const save = async () => {
      const { city, ...typed } = values(form);
      // The company can have a question of its own, so what is typed here is kept first.
      await saveContact(typed);
      if (noCity && city) {
        await call("PUT", "", { ...app.firm, city });
        app.firm.city = city;
      }
      answer = missing.every(([key]) => typed[key]) && (!noCity || Boolean(city));
      if (!answer) return say("Completați toate datele cerute", true);
      dialog.close();
    };
    const dialog = panel("Date care lipsesc din declarație", form, el("div", { class: "bar" }, button("_Salvez", save, { class: "main" }), button("_Renunț", () => dialog.close())));
    form.addEventListener("submit", (e) => { e.preventDefault(); guarded(save)(e); });
    dialog.addEventListener("close", () => resolve(answer));
    form.querySelector("input").focus();
  });
}

function problems(data) {
  if (!data.problems.length) return [el("p", { class: "note" }, "Nu există probleme. Fișierul poate fi generat.")];
  return [el("ul", { class: "checks" }, ...data.problems.map((p) => {
    if (p.entry === null && p.document === null) return el("li", { class: p.blocking ? "bad" : "" }, p.message);
    const input = codeInput(p.message);
    return el("li", { class: "bad" }, p.message, " ", input, " ", button("Aleg codul", () => (p.entry !== null
      ? choose("/saft/entry-code", { entry: p.entry, code: input.value.trim() })
      : choose("/saft/document-code", { document: p.document, rate: p.rate, code: input.value.trim() }))));
  }))];
}

const productName = (data, code) => data.products.find((p) => p.code === code)?.name ?? "";
const partnerColumns = [text("Cod", "code"), text("Cod SAF-T", "registration"), text("Denumire", "name"), text("Țara", "country"), text("Județ", "county"), text("Localitate", "city"), text("Analitic", "account"), text("Analitic SAF-T", "saft_account"),
  side("Debit inițial", "opening", false), side("Credit inițial", "opening", true), side("Debit final", "closing", false), side("Credit final", "closing", true)];

function master(data, s) {
  const tables = {
    accounts: () => [[text("Cont", "symbol"), text("Cont SAF-T", "account"), text("Denumire", "name"), { title: "Tip taxă prestabilit", show: (a) => a.tax_type },
      { title: "Cod taxă prestabilit", show: (a) => codeInput(`Cod taxă prestabilit ${a.symbol}`, { value: a.tax_code, class: "code-cell",
        onchange: guarded((e) => choose("/saft/account-code", { account: a.symbol, code: e.target.value.trim() })) }) },
      { title: "Tip", show: (a) => a.kind[0] }, side("Debit inițial", "opening", false), side("Credit inițial", "opening", true), num("Rulaj debit", "debit"), num("Rulaj credit", "credit"),
      side("Debit final", "closing", false), side("Credit final", "closing", true)], data.accounts],
    customers: () => [partnerColumns, data.partners.filter((p) => !p.supplier)],
    suppliers: () => [partnerColumns, data.partners.filter((p) => p.supplier)],
    products: () => [[text("Cod", "code"), text("Denumire", "name"), text("UM", "unit"), text("UM SAF-T", "saft_unit"), text("Tip", "item_type"), text("Cod bare", "barcode"), text("Cod NC", "nc_code"), text("Grupa", "group")], data.products],
    stock: () => [[text("Cod", "product"), text("Gestiune", "warehouse_name"), plain("Denumire", (r) => productName(data, r.product)), plain("UM", (r) => data.products.find((p) => p.code === r.product)?.unit ?? ""), text("UM SAF-T", "unit"), text("Tip", "item_type"),
      ...[["Stoc inițial", "opening_quantity"], ["Cant. intrată", "in_quantity"], ["Cant. ieșită", "out_quantity"], ["Stoc final", "closing_quantity"]].map(([title, key]) => ({ ...text(title, key), num: true, sort: (r) => Number(r[key]) })),
      num("Preț mediu", "unit_price"), num("Sold inițial", "opening_value"), num("Val. intrată", "in_value"), num("Val. ieșită", "out_value"), num("Sold final", "closing_value")], data.stock],
    assets: () => [[text("Nr. inventar", "number"), text("Denumire", "name"), text("Cont SAF-T", "account"), plain("Cod furnizor", (a) => a.supplier?.registration ?? ""), plain("Denumire furnizor", (a) => a.supplier?.name ?? ""), date("Data de achiziție", "date"), text("Cod clasă", "class"),
      text("Durată (luni)", "months"), text("Amortizare", "method"), text("% pe an", "yearly_percent"), num("Cost la început", "cost_begin"), num("Modernizări", "addition"), num("Ieșiri", "disposal"), num("Valoare inventar", "cost_end"), num("Rămasă la început", "book_begin"),
      num("Amortizare în an", "depreciation"), num("Amortizare cumulată", "accumulated"), num("Valoare rămasă finală", "book_end")], data.assets],
  };
  const [columns, rows] = tables[s.list]();
  return [tabBar(lists, s.list, async (key) => { s.list = key; await redraw(); }), grid(columns, rows, { remember: () => {} })];
}

function journal(data) {
  let selected = null;
  const chosen = codeInput("Cod de taxă pentru articol");
  const numberOf = new Map(data.entries.map((e, i) => [e, i + 1]));
  const total = (key) => (rows) => lei(rows.reduce((s, e) => s + cents(e[key]), 0));
  const table = grid([{ title: "Nr.", num: true, show: (e) => numberOf.get(e) }, text("Nr. document", "document"), date("Data", "date"), text("Explicație", "explanation"), text("Cont debit", "debit"), text("SAF-T debit", "debit_saft"), text("Cont credit", "credit"),
    text("SAF-T credit", "credit_saft"), amount("Suma", (e) => e.amount, total("amount")), amount("Bază de calcul taxă", (e) => e.tax_base, total("tax_base")), text("%", "tax_percent"), amount("Taxă", (e) => e.tax_amount, total("tax_amount")),
    text("Tip taxă debit", "debit_type"), text("Cod taxă debit", "debit_code"), text("Tip taxă credit", "credit_type"), text("Cod taxă credit", "credit_code"), text("Tip", "kind")], data.entries, { total: data.entries, remember: (e) => { selected = e; } });
  return [el("div", { class: "bar stay" }, "Codul articolului selectat:", chosen,
    button("Salvez codul", () => (selected ? choose("/saft/entry-code", { entry: selected.id, code: chosen.value.trim() }) : say("Selectați un articol", true)))), table];
}

function invoices(data, sale) {
  const lines = el("div");
  const rows = data.invoices.filter((i) => i.sale === sale);
  const kept_ = (t) => /^3[59]/.test(t.code);
  const codesOf = (l, wanted) => l.taxes.filter((t) => kept_(t) === wanted).map((t) => t.code).join(" ");
  const detail = (i) => lines.replaceChildren(el("h2", {}, `Liniile documentului ${i.number}`), grid([plain("Nr.", (l) => l.number), text("Gestiune", "warehouse"), text("Denumire", "name"), text("Cont", "symbol"), text("Cont SAF-T", "account"), text("Cantitate", "quantity"), text("UM", "unit"), num("Preț unitar", "price"),
    num("Valoare", "value"), plain("TVA %", (l) => l.rate.replace(/\.00$/, "")), amount("TVA", (l) => lei(l.taxes.reduce((sum, t) => sum + cents(t.amount), 0))), plain("Nedeductibil", (l) => ({ N50: "50%", I: "100%" }[l.deductibility] ?? "")),
    plain("Cod taxă", (l) => codesOf(l, false)), plain("Cod taxă nedeductibil", (l) => codesOf(l, true))], i.lines));
  const table = grid([text("Nr. doc.", "number"), text("Tip SAF-T", "invoice_type"), text("Cod", "partner"), text("Denumire", "name"), flag("TVA Î", "cash_vat"), date("Data", "date"), plain("Data doc.", (i) => (i.document_date ? date("", "document_date").show(i) : "")), num("Valoare", "net"),
    { title: "TVA", num: true, show: (i) => money(lei(cents(i.gross) - cents(i.net))) }, num("Total", "gross")], rows, { onselect: detail, selected: (i) => i === rows[0] });
  if (rows.length) detail(rows[0]);
  if (sale) return [table, lines];
  const rate = field("Pro-rata de deducere %", "pro_rata", data.pro_rata, { inputmode: "decimal" });
  rate.title = "Se reține cu decontul 300 al lunii și ajunge în fișier la achizițiile cu pro-rată";
  rate.addEventListener("change", guarded(async (e) => {
    await book("PUT", `/declarations/300/${state().month}`, { pro_rata: e.target.value.trim().replace(",", ".") });
    await load();
    await redraw();
    say("Pro-rata a fost salvată");
  }));
  return [el("div", { class: "bar stay" }, rate), table, lines];
}

function payments(data, s) {
  let payment = null;
  const [tax, base, percent, note] = [codeInput("Cod de impozit la plată"), el("input", { size: "10", "aria-label": "Baza impozit reținere sursă", placeholder: "bază" }), el("input", { size: "5", "aria-label": "% impozit", placeholder: "%" }),
    el("input", { "aria-label": "Detalii impozit cu reținere la sursă", placeholder: "detalii" })];
  const only = choice("Operațiuni", "side", [["", "Toate operațiunile"], ["C", "Plăți"], ["D", "Încasări"]], s.side);
  only.addEventListener("change", guarded(async (e) => { s.side = e.target.value; await redraw(); }));
  const remember = (p) => {
    payment = p;
    tax.value = p.tax_code === "000000" ? "" : p.tax_code;
    [base.value, percent.value, note.value] = [cents(p.tax_base) ? p.tax_base : "", Number(p.tax_percent) ? p.tax_percent : "", p.tax_note];
  };
  return [el("div", { class: "bar stay" }, only, "Impozit la operațiunea selectată:", tax, base, percent, note, button("Salvez impozitul", () => (payment
    ? choose("/saft/payment", { entry: payment.entry, code: tax.value.trim(), base: base.value.trim() || "0", percent: percent.value.trim() || "0", note: note.value })
    : say("Selectați o plată sau o încasare", true)))),
  grid([{ title: "Preluat", show: (p) => el("input", { type: "checkbox", "aria-label": `Preluat ${p.number}`, checked: p.taken, onchange: guarded((e) => choose("/saft/payment-taken", { entry: p.entry, taken: e.target.checked }, e.target.checked ? "Operațiunea intră în fișier" : "Operațiunea nu intră în fișier")) }) },
    date("Data", "date"), text("Număr", "number"), text("Metoda", "method"), text("Cont SAF-T", "account"), text("Cod partener", "partner"), text("Documente stinse", "settled"), text("D/C", "side"), num("Suma", "amount"), { title: "Tip taxă", show: (p) => (p.tax_code === "000000" ? "000" : p.tax_code.slice(0, 3)) }, text("Cod taxă", "tax_code"),
    num("Bază impozit reținere", "tax_base"), text("% impozit", "tax_percent"), { title: "Impozit reținut", num: true, show: (p) => (cents(p.tax_base) ? money(lei(Math.round((cents(p.tax_base) * Number(p.tax_percent)) / 100))) : "") }, text("Detalii impozit cu reținere la sursă", "tax_note"), text("Explicație", "description")],
  data.payments.filter((p) => !s.side || p.side === s.side).map((p) => ({ ...p, id: p.entry })), { remember })];
}

function documents(data, s) {
  const assetOf = (m) => data.assets.find((a) => a.number === m.asset);
  const tables = {
    sales: () => invoices(data, true),
    purchases: () => invoices(data, false),
    payments: () => payments(data, s),
    movements: () => [grid([date("Data", "date"), text("Nr. doc.", "document"), text("Cod", "product"), text("Gestiune", "warehouse"), plain("Denumire", (m) => productName(data, m.product)), plain("Explicație", (m) => [m.document_type, m.partner].filter(Boolean).join(" ")),
      plain("UM", (m) => data.products.find((p) => p.code === m.product)?.unit ?? ""), text("UM SAF-T", "unit"), text("Tip op. SAF-T", "code"), { ...text("Cantitate", "quantity"), num: true, sort: (m) => Number(m.quantity) },
      { title: "Preț", num: true, show: (m) => (Number(m.quantity) ? (Number(m.value) / Number(m.quantity)).toFixed(4) : "") }, num("Valoare", "value")], data.movements)],
    assetMovements: () => [grid([text("Nr. inventar", "asset"), plain("Denumire", (m) => assetOf(m)?.name ?? ""), plain("Cod furnizor", (m) => assetOf(m)?.supplier?.registration ?? ""), plain("Denumire furnizor", (m) => assetOf(m)?.supplier?.name ?? ""), date("Data", "date"), text("Cod tranzacție", "code"),
      text("Descriere", "description"), num("Valoare contabilă", "cost"), num("Valoare netă", "amount")], data.asset_movements)],
  };
  return [tabBar(sources, s.source, async (key) => { s.source = key; await redraw(); }), ...tables[s.source]()];
}

function codeWindow() {
  const table = grid([text("Cod", "code"), text("Grupa", "group"), text("Cota %", "rate"), text("Denumire", "name")], codes);
  const dialog = panel("Coduri taxe și impozite", quickSearch(() => table), el("div", { class: "found" }, table), el("div", { class: "bar" }, button("Închid", () => dialog.close(), { class: "main" })));
}

async function clearCodes() {
  if (!await ask("Anulați toate codurile de taxă alese de mână pentru articole și documente?")) return;
  const count = await book("DELETE", "/saft/codes-chosen");
  await load();
  await redraw();
  say(`Coduri anulate: ${count}`);
}

async function saft(root) {
  const s = state();
  const stopping = s.data?.problems.filter((p) => p.blocking).length;
  const month = el("div", { class: "bar stay" }, field(["T", "NT"].includes(s.declaration) ? "Luna (ultima din trimestru)" : "Luna", "month", s.month, { type: "month" }),
    button("_Actualizare date", async () => { await load(); if (s.tab === "general") s.tab = "master"; await redraw(); }, { class: "main" }),
    ...declarationButtons(async () => {
      if (!await completed()) return null;
      await load();
      const blocking = s.data.problems.filter((p) => p.blocking).length;
      if (blocking) {
        s.tab = "problems";
        await redraw();
        return say(`Rezolvați ${counted(blocking, "o problemă", "probleme")} înainte de generare`, true);
      }
      await redraw();
      return textFile(`/api/companies/${app.firm.code}/saft/file${query(request())}`);
    }), ...(s.data ? [el("span", { class: "note" }, `${s.data.entries.length} articole, ${s.data.invoices.length} facturi, ${s.data.payments.length} plăți și încasări${stopping ? `, ${counted(stopping, "o problemă", "probleme")} de rezolvat` : ""}`)] : []));
  month.addEventListener("change", guarded(async (event) => {
    if (event.target.name !== "month") return;
    s.month = event.target.value;
    s.data = null;
    await redraw();
  }));
  const found = s.data?.problems.length;
  const tabs = tabBar([...pages, ["problems", found ? `Probleme (${found})` : "Probleme"]], s.tab, async (key) => { s.tab = key; await redraw(); });
  const content = s.tab === "general" ? await general(s)
    : s.data ? { problems, master, journal, documents }[s.tab](s.data, s)
      : [el("p", { class: "note" }, "Apăsați „Actualizare date” pentru a încărca tabelele perioadei.")];
  show(root, "Declarația 406 (SAF-T)", month, tabs, ...content, await codeList(), el("div", { class: "bar" }, button("Coduri taxe și impozite...", codeWindow), button("Anulare coduri puse manual", clearCodes, { title: "Șterge codurile de taxă alese de mână pentru articole și documente. Cele de pe conturi și de pe plăți rămân." })));
}

export const saftScreens = { saft };
