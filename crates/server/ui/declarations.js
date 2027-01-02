// Returns 300, 301, 390 and 394, shown as tabs of the VAT journals screen.
import { declarationButtons, fieldsForm } from "./files.js";
import { verifyAllBar, verifyTaken } from "./online.js";
import { amount, app, ask, book, button, cents, check, choice, date, el, field, flag, grid, guarded, iso, money, monthNames, open, query, roDate, say, short, show, text, today, values, newDate } from "./ui.js";
import { printSheet } from "./panel.js";
import { taxOrderWindow } from "./tax-orders.js";
import { openDocument } from "./vat-journal.js";

const lei = (value) => (value === null || value === undefined ? "" : String(value).replace(/\B(?=(\d{3})+$)/g, "\u00a0"));
/** A declaration is of the month that is over. When today is outside the interval of work, it
 * is of the month of a new record. */
export const declared = () => (newDate() === iso(today) ? iso(new Date(today.getFullYear(), today.getMonth(), 0)) : newDate()).slice(0, 7);
const reload = () => open("vat");

function monthBar(...extra) {
  app.declarationMonth ||= declared();
  const bar = el("div", { class: "bar" }, field("Luna", "month", app.declarationMonth, { type: "month" }), ...extra);
  bar.addEventListener("change", guarded(async (event) => {
    if (event.target.name !== "month") return;
    app.declarationMonth = values(bar).month;
    await reload();
  }));
  return bar;
}

/** A month without a valid period shows why, and still lets another one be chosen. */
async function load(root, heading, path) {
  app.declarationMonth ||= declared();
  try {
    return await book("GET", `${path}/${app.declarationMonth}`);
  } catch (error) {
    show(root, ...heading, monthBar(), el("p", { class: "bad" }, error.message));
    return null;
  }
}

/** The pages of one return. The page in front is kept while the window is open. */
function subPages(form, pages, more = []) {
  app.vatPages ??= {};
  const active = pages.some(([key]) => key === app.vatPages[form]) ? app.vatPages[form] : pages[0][0];
  const bar = el("div", { class: "bar tabs pages-of" }, ...pages.map(([key, label]) => button(label, async () => { app.vatPages[form] = key; await reload(); }, { "aria-pressed": String(key === active) })), ...more);
  return { active, bar };
}
const block = (title, ...nodes) => el("fieldset", { class: "form block" }, el("legend", {}, title), ...nodes);
/** Saves the fields of several blocks: those of the return, and those of the declarant. */
const saveBlocks = (node, form, month, list, declarant) => el("div", { class: "bar" }, button("_Salvez", async () => {
  const read = values(node);
  await book("PUT", `/declarations/${form}/${month}`, Object.fromEntries(list.filter((name) => name in read).map((name) => [name, read[name] === true ? "1" : read[name] === false ? "0" : read[name]])));
  const own = Object.fromEntries(["last_name", "first_name", "function", "phone", "email"].filter((k) => `own_${k}` in read).map((k) => [k, read[`own_${k}`]]));
  if (declarant && Object.keys(own).length) await book("PUT", "/declarant", { ...declarant, ...own });
  await reload();
  say("Salvat");
}, { class: "main" }));
const own = (declarant, list) => list.map(([key, label]) => field(label, `own_${key}`, declarant[key] ?? ""));

/** `CAEN vechi`: the file takes the code of CAEN Rev.2, which is typed beside the tick. */
function oldCaen(form, month, fields) {
  const save = (changed) => async () => { await book("PUT", `/declarations/${form}/${month}`, changed()); await reload(); };
  const code = el("input", { name: "caen_rev2", value: fields.caen_rev2 ?? "", size: 5, maxlength: 4, inputmode: "numeric", "aria-label": "Cod CAEN Rev.2", placeholder: "Rev.2", hidden: fields.caen_old !== "1", onchange: guarded((e) => save(() => ({ caen_rev2: e.target.value.trim() }))()) });
  return el("span", { class: "old-caen" }, el("label", { class: "check", title: "ANAF primește și codurile CAEN Rev.2" }, el("input", { type: "checkbox", checked: fields.caen_old === "1",
    onchange: guarded((e) => save(() => ({ caen_old: e.target.checked ? "1" : "0" }))()) }), "CAEN vechi"), code);
}

const notices = (list) => list.map((n) => el("p", { class: "bad" }, n));
/** The payment order of the VAT of this return and month. */
const payVat = (source, disabled = false) => button("Tipărire OP...", () => taxOrderWindow(source, app.declarationMonth),
  { disabled, title: disabled ? "Nu există TVA de plată în această perioadă" : "Ordin de plată sau foaie de vărsământ pentru TVA" });
const tick = (label, checked, change) => el("input", { type: "checkbox", "aria-label": label, checked, onchange: guarded(change) });

/** `Alte informații` of return 300, with the blocks of the reference program. */
async function information300(data, month) {
  const [declarant, unpaid] = await Promise.all([book("GET", "/declarant"), book("GET", `/d300/${month}/information`)]);
  const { fields, books } = data;
  const waiting = ["A. Livrări cu TVA neexigibilă în sold, din care", "A1. Realizate în ultimele 6 luni", "B. Achiziții cu TVA neexigibilă în sold, din care", "B1. Realizate în ultimele 6 luni"];
  const value = (r) => el("input", { name: `info:${r.key}`, "aria-label": r.label, value: String(r.value), inputmode: "numeric", class: r.value === r.computed ? "num" : "num typed", title: `Calculat: ${r.computed}` });
  const result = (label, sum) => el("label", {}, label, el("output", {}, money(sum)));
  const ticks = (list) => list.map(([name, label]) => check(label, name, fields[name] === "1"));
  const names = ["carry", "refund", "pro_rata", "bank", "account", "cereale", "mobile", "cipuri", "console"];
  const node = el("div", { class: "form blocks" },
    el("div", {},
      el("label", { class: "check" }, el("input", { type: "checkbox", name: "carry", checked: fields.carry !== "0" }), "Cu preluarea automată a soldurilor perioadei precedente"),
      block("Persoana autorizată", ...own(declarant, [["last_name", "Numele"], ["first_name", "Prenumele"], ["function", "Funcția"]])),
      block("Informații privind TVA nedeductibilă sau neexigibilă (bază, TVA)", ...waiting.map((label, at) => el("div", { class: "pair-of" }, el("span", {}, label), value(unpaid[2 * at]), value(unpaid[2 * at + 1])))),
      block("Date pentru fișier", ...own(declarant, [["phone", "Telefon"], ["email", "E-mail"]]), field("Banca (dacă diferă)", "bank", fields.bank ?? ""), field("Contul (dacă diferă)", "account", fields.account ?? ""))),
    el("div", {},
      block("Rezultate contabile", result("Rulaj debitor 4426", books.deductible), result("Rulaj creditor 4427", books.collected), result("Sold final 4423", books.payable), result("Sold final 4424", books.negative)),
      block("Bifați dacă ați efectuat următoarele acțiuni cu taxare inversă", ...ticks([["cereale", "Livrări de cereale și plante tehnice"], ["mobile", "Livrări de telefoane mobile"],
        ["cipuri", "Livrări de dispozitive cu circuite integrate"], ["console", "Livrări de console de jocuri, tablete PC și laptopuri"]])),
      block("Bifați dacă doriți rambursare de TVA", ...ticks([["refund", "Solicit rambursarea soldului sumei negative a TVA"]]), field("Pro rata de deducere %", "pro_rata", fields.pro_rata ?? "", { inputmode: "decimal" }))));
  refundOnlyWhenNegative(node, data);
  node.append(el("div", { class: "bar" }, button("_Salvez", async () => {
    const read = values(node);
    const typedInfo = Object.fromEntries(unpaid.map((r) => [`info:${r.key}`, read[`info:${r.key}`] === String(r.computed) ? "" : read[`info:${r.key}`]]));
    await book("PUT", `/declarations/300/${month}`, { ...typedInfo, ...Object.fromEntries(names.map((name) => [name, read[name] === true ? (name === "carry" ? "" : "1") : read[name] === false ? "0" : read[name]])) });
    await book("PUT", "/declarant", { ...declarant, ...Object.fromEntries(["last_name", "first_name", "function", "phone", "email"].map((k) => [k, read[`own_${k}`]])) });
    await reload();
    say("Salvat");
  }, { class: "main" })));
  return node;
}

async function return300(root, heading) {
  const data = await load(root, heading, "/d300");
  if (!data) return;
  const month = app.declarationMonth;
  const pages = subPages("300", [["rows", "Indicatori"], ["info", "Alte informații"]], [oldCaen("300", month, data.fields)]);
  const editor = el("div");
  const edit = (row) => {
    const manual = data.fields[`row:${row.row}`]?.split(";") ?? ["", ""];
    const form = el("form", { class: "form" },
      ...(row.base === null ? [] : [field(`Baza, rândul ${row.row}`, "base", manual[0], { inputmode: "numeric" })]),
      ...(row.vat === null ? [] : [field(`TVA, rândul ${row.row}`, "vat", manual[1] ?? "", { inputmode: "numeric" })]));
    const save = async (value) => {
      await book("PUT", `/declarations/300/${month}`, { [`row:${row.row}`]: value });
      await reload();
    };
    form.append(el("div", { class: "bar" },
      button("Salvez celula", async () => { const v = values(form); await save(`${v.base ?? ""};${v.vat ?? ""}`); }),
      button("Revin la suma calculată", () => save(""))));
    editor.replaceChildren(el("h2", {}, `Modificare manuală, rândul ${row.row}`), form);
  };
  const accounts = el("div");
  const turnovers = async () => {
    const balance = await book("GET", `/trial-balance${query({ from: data.from, to: data.to, level: "analytic", with: "442", without: "", off_balance: false })}`);
    accounts.replaceChildren(el("h2", {}, "Rulaje și solduri ale conturilor de TVA"), grid([text("Cont", "account"), text("Denumire", "name"),
      amount("Rulaj debit", (r) => r.current.debit), amount("Rulaj credit", (r) => r.current.credit), amount("Sold debitor", (r) => r.final.debit), amount("Sold creditor", (r) => r.final.credit)],
    balance.rows.filter((r) => r.account.startsWith("442"))));
  };
  const page = pages.active === "rows"
    // As the reference program, every row of the form stands, also the empty ones. Rows typed by hand stand out.
    ? [grid([text("Cont", "account"), text("Denumirea indicatorilor", "name"), text("Nr.", "row"), { title: "Valoare", num: true, show: (r) => lei(r.base || null) },
      { title: "TVA", num: true, show: (r) => lei(r.vat || null) }], data.rows, { onselect: guarded(edit), rowClass: (r) => (r.manual ? "direct" : "") }), editor]
    : [await information300(data, month)];
  const chosen = el("label", {}, "Modific rândul", el("select", { name: "row", onchange: guarded((e) => e.target.value && edit(data.rows.find((r) => r.row === e.target.value))) },
    el("option", { value: "" }, ""), ...data.rows.map((r) => el("option", { value: r.row }, r.row))));
  show(root, ...heading,
    monthBar(button("_Actualizare date", reload), ...(pages.active === "rows" ? [chosen] : []), ...declarationButtons(() => book("GET", `/d300/${month}/xml`), { form: () => [`/d300/${month}/form`], xml: false }),
      button("Verific conturile de TVA", turnovers),
      button("Salvez decontul", async () => { await book("POST", `/d300/${month}/saved`, {}); await reload(); say("Decontul a fost salvat"); }),
      payVat("300", !data.rows.some((r) => r.row === "44" && r.vat > 0)),
      ...(data.saved ? [button("Șterg decontul salvat", async () => { await book("DELETE", `/d300/${month}/saved`); await reload(); })] : [])),
    pages.bar,
    el("p", { class: "note" }, `Perioada ${roDate(data.from)} - ${roDate(data.to)}. ${data.saved ? "Există un decont salvat." : "Decontul nu este salvat."}`),
    ...notices(data.notices), ...page, accounts);
}

/** As the reference program, a refund can be asked for only when the period ends with a negative balance. */
function refundOnlyWhenNegative(form, data) {
  form.querySelector("[name=refund]").disabled = !data.refund && !data.rows.some((r) => r.row === "45" && r.vat > 0);
  return form;
}

const partnerTypes = [["", "Toți terții"], ["in", "Furnizori"], ["out", "Clienți"], ["invalid", "Coduri invalide"],
  ["1", "1 - plătitor de TVA din România"], ["2", "2 - neînregistrat în scopuri de TVA"], ["3", "3 - din alt stat membru"], ["4", "4 - din afara UE"]];

/** Changes fields of a supplier or customer from the declaration, so that the list is right. */
async function correctPartner(row, changes) {
  const list = row.direction === "in" ? "/suppliers" : "/customers";
  const partner = (await book("GET", list)).find((p) => p.id === row.partner);
  await book("PUT", `${list}/${row.partner}`, { ...partner, ...changes });
}

async function declaration394(root, heading) {
  const data = await load(root, heading, "/d394");
  if (!data) return;
  const month = app.declarationMonth;
  const { reverse, person } = await book("GET", "/fiscal-codes");
  const save = async (fields) => { await book("PUT", `/declarations/394/${month}`, fields); await reload(); };
  const keyOf = (p) => `${p.direction}:${p.partner}`;
  const documents = el("div", { class: "of-partner" });
  const showDocuments = (partner) => {
    app.partner394 = keyOf(partner);
    const needsCode = (d) => (partner.partner_type === 1 && ["V", "C"].includes(d.operation)) || (partner.person && d.operation === "N");
    const codes = (d) => el("select", { "aria-label": `Cod produs ${d.number}`, onchange: guarded((e) => save({ [`code:${d.document}`]: e.target.value })) },
      el("option", { value: "" }, ""), ...(partner.person ? person : reverse).map(([code, name]) => el("option", { value: code, selected: data.fields[`code:${d.document}`] === code }, `${code} ${name}`)));
    const code = field("Cod fiscal / CNP al terțului", "tax_code", partner.tax_code);
    const corrected = el("div", { class: "bar stay" }, code, button("Corectez codul", async () => {
      // A Romanian VAT payer keeps the RO prefix, which decides the type of the partner.
      const typed = values(corrected).tax_code;
      await correctPartner(partner, { tax_code: partner.partner_type === 1 && /^\d+$/.test(typed) ? `RO${typed}` : typed });
      await reload();
      say("Codul a fost corectat și în nomenclator");
    }));
    documents.replaceChildren(el("h2", {}, `Documente: ${partner.name}`), corrected, grid([text("Tip", "operation"), date("Data", "date"), text("Nr. document", "number"),
      flag("TVA Î", "cash_vat"), { title: "TVA %", num: true, show: (d) => d.rate }, amount("Valoare", (d) => d.base), amount("TVA", (d) => d.vat),
      { title: "Preluat", show: (d) => tick(`Preluat ${d.number}`, d.included, (e) => save({ [`doc:${d.document}`]: e.target.checked ? "1" : "0" })) },
      { title: "Cod produs", show: (d) => (needsCode(d) ? codes(d) : "") },
      { title: "", show: (d) => button("Deschid", () => openDocument({ document: d.document, date: d.date })) }],
    partner.documents), el("div", { class: "boxes" }, el("span", {}, `Total ${partner.direction === "in" ? "intrări de la" : "ieșiri la"} terțul curent`, el("output", {}, money(partner.base)), el("output", {}, money(partner.vat)))));
  };
  const holds = (p) => ({ "": true, in: p.direction === "in", out: p.direction === "out", invalid: p.invalid }[app.type394 ?? ""] ?? String(p.partner_type) === app.type394);
  const shown = () => data.partners.filter(holds);
  /** Ticks, of the partners in sight, those that `wanted` names and no other. */
  const only = (wanted) => save(Object.fromEntries(shown().map((p) => [`partner:${p.partner}`, wanted(p) ? "1" : "0"])));
  const holder = el("div");
  const list = () => holder.replaceChildren(grid([text("Cod", "code"), text("Denumire", "name"), text("Țara", "country"),
    { title: "Cod fiscal", show: (p) => (p.invalid ? el("span", { class: "bad", title: "Cifra de control nu se potrivește" }, p.tax_code) : p.tax_code) },
    flag("Afiliat", "affiliate"), { title: "Tip 394", num: true, show: (p) => p.partner_type },
    { title: "PJ/PF", show: (p) => (p.person ? "PF" : "PJ") },
    { title: "Preluat", show: (p) => tick(`Preluat ${p.name}`, p.included, (e) => save({ [`partner:${p.partner}`]: e.target.checked ? "1" : "0" })) },
    amount("Valoare", (p) => p.base), amount("TVA", (p) => p.vat)],
  shown(), { onselect: guarded(showDocuments), selected: (p) => keyOf(p) === app.partner394 }));
  const filter = el("div", { class: "bar" }, choice("Toți terții", "type", partnerTypes, app.type394 ?? ""),
    button("Bifez toți", () => only(() => true)),
    button("Numai cei cu RO", () => only((p) => /^RO/i.test(p.tax_code))),
    button("Debifez fără cod sau cu CNP", () => only((p) => p.included && p.tax_code !== "" && !p.person)),
    button("Debifez toți", () => only(() => false)),
    button("Renunț la modificările manuale", () => save(Object.fromEntries(Object.keys(data.fields).filter((k) => /^(partner|doc|code):/.test(k)).map((k) => [k, ""])))));
  filter.addEventListener("change", (event) => {
    app.type394 = event.target.value;
    list();
    follow();
  });
  const addresses = () => {
    const people = data.partners.filter((p) => p.person && !p.tax_code);
    const rows = people.map((p) => ({ p, ...Object.fromEntries(["county", "city", "address"].map((key) => [key, el("input", { value: p[key], "aria-label": `${key} ${p.name}` })])) }));
    return el("div", {}, el("p", { class: "note" }, "Persoanele fizice fără CNP preluate în declarație. Adresele se salvează și în nomenclator."), grid([{ title: "Nume", show: (r) => r.p.name }, { title: "Județ", show: (r) => r.county },
      { title: "Localitate", show: (r) => r.city }, { title: "Adresă", show: (r) => r.address }], rows),
    el("div", { class: "bar" }, button("Salvez adresele în nomenclator", async () => {
      for (const r of rows) {
        const changes = { county: r.county.value.trim(), city: r.city.value.trim(), address: r.address.value.trim() };
        if (Object.entries(changes).some(([key, value]) => value !== r.p[key])) await correctPartner(r.p, changes);
      }
      await reload();
      say("Adresele au fost salvate");
    })));
  };
  // As the reference program, "Actualizare date" drops what was chosen by hand; here it asks first.
  const update = async () => {
    const chosen = Object.keys(data.fields).filter((k) => /^(partner|doc|code):/.test(k));
    if (!chosen.length) return reload();
    if (!(await ask("Actualizare date renunță la bifele și codurile de produs schimbate de dvs. Continuați?"))) return;
    await save(Object.fromEntries(chosen.map((k) => [k, ""])));
  };
  // As the reference program, a partner is always in front, with its documents beside the list.
  const follow = () => {
    const current = shown().find((p) => keyOf(p) === app.partner394) ?? shown()[0];
    if (current) showDocuments(current);
    else documents.replaceChildren(el("p", { class: "note" }, "Nu există terți în lista aceasta."));
  };
  const answer = el("div", { class: "checked394" });
  const checks = verifyTaken(() => data.partners.find((p) => keyOf(p) === app.partner394), () => data.partners.filter((p) => p.included), async (result) => {
    // The register can have changed the type of a partner, so the declaration is read again.
    await reload();
    document.querySelector("#screen .checked394")?.replaceChildren(result);
  });
  const pages = subPages("394", [["operations", "Operațiuni"], ["info", "Alte informații"], ["addresses", "Adrese PF fără CNP"]], [oldCaen("394", month, data.fields)]);
  let page;
  if (pages.active === "operations") {
    follow();
    list();
    page = [filter, el("div", { class: "pair d394" }, holder, el("div", {}, documents, ...(checks.length ? [el("div", { class: "bar stay checks" }, ...checks)] : []))), answer,
      ...verifyAllBar("suppliers", "Verificare furnizori"), ...verifyAllBar("customers", "Verificare clienți")];
  } else page = [pages.active === "info" ? information394(data, month, await book("GET", "/declarant")) : addresses()];
  show(root, ...heading, monthBar(button("Actualizare date", update), ...declarationButtons(() => book("GET", `/d394/${month}/xml`), { form: () => [`/d394/${month}/form`] })), pages.bar, ...notices(data.notices), ...page);
}

/** `Alte informații` of return 394, with the blocks of the reference program. */
function information394(data, month, declarant) {
  const { fields } = data;
  const typed_ = (list) => list.map(([name, label, props]) => field(label, name, fields[name] ?? "", props));
  const ticks = (list) => list.map(([name, label]) => check(label, name, fields[name] === "1"));
  const names = ["rep_name", "rep_address", "rep_quality", "rep_code", "rep_phone", "rep_mail", "prep_name", "prep_quality", "prep_code", "prep_person", "consult", "registers", "receipts", "refund",
    "cash_vat", "series", "series_from", "series_to"];
  const node = el("div", { class: "form blocks" },
    el("div", {},
      block("Reprezentant fiscal / legal / împuternicit / administrator (gol: declarantul)", ...typed_([["rep_name", "Nume+Prenume / Denumire"], ["rep_address", "Adresa (gol: a societății)"], ["rep_quality", "Funcția / Calitatea"],
        ["rep_code", "CNP / NIF", { inputmode: "numeric", maxlength: 13 }], ["rep_phone", "Telefon", { maxlength: 15 }], ["rep_mail", "Mail"]])),
      block("Persoana care întocmește declarația (gol: societatea)", ...typed_([["prep_name", "Numele și prenumele / Denumirea"], ["prep_quality", "Funcția / Calitatea"], ["prep_code", "CNP / NIF / CUI", { inputmode: "numeric", maxlength: 13 }]]),
        ...ticks([["prep_person", "Este persoană fizică"]])),
      ...ticks([["consult", "Doresc ca partenerii mei să poată vizualiza operațiunile declarate"]]),
      ...typed_([["registers", "Nr. de AMEF (case de marcat)", { inputmode: "numeric" }], ["receipts", "Numărul bonurilor fiscale (gol: din documente)", { inputmode: "numeric" }]])),
    el("div", {},
      block("Bifați dacă doriți rambursare de TVA", ...ticks([["refund", "Solicit rambursarea soldului sumei negative a TVA"]])),
      block("Facturi emise", ...ticks([["cash_vat", "Aplic TVA la încasare"]]), ...typed_([["series", "Seria facturilor"], ["series_from", "Primul număr alocat (gol: din Numere și serii)"], ["series_to", "Ultimul număr alocat"]])),
      block("Declarant", ...own(declarant, [["last_name", "Numele"], ["first_name", "Prenumele"], ["function", "Funcția"], ["phone", "Telefon"], ["email", "E-mail"]]))));
  node.append(saveBlocks(node, "394", month, names, declarant));
  return node;
}

const operationNames = { A: "A - Achiziție intracom.", L: "L - Livrare intracom.", T: "T - Triunghiulară", P: "P - Prestare intracom.", S: "S - Achiziție servicii" };

async function declaration390(root, heading) {
  const data = await load(root, heading, "/d390");
  if (!data) return;
  const month = app.declarationMonth;
  const save = async (fields) => { await book("PUT", `/declarations/390/${month}`, fields); await reload(); };
  const totalOf = (type) => () => lei(data.operators.filter((o) => o.operation === type && o.included).reduce((sum, o) => sum + o.amount, 0));
  const column = (type) => ({ title: operationNames[type], num: true, show: (o) => (o.operation === type ? lei(o.amount) : ""), total: totalOf(type) });
  let chosen = null;
  show(root, ...heading, monthBar(button("Actualizare date", reload), ...declarationButtons(() => book("GET", `/d390/${month}/xml`), { form: () => [`/d390/${month}/form`] })), ...notices(data.notices),
    grid([text("Țara", "country"), text("Cod operator", "code"), text("Denumire", "name"), ...["A", "L", "T", "P", "S"].map(column),
      { title: "Preluat", show: (o) => tick(`Preluat ${o.name} ${o.operation}`, o.included, (e) => save({ [o.key]: e.target.checked ? "0" : "1" })) }], data.operators,
    { remember: (o) => { chosen = o; }, total: data.operators }),
    await viesBar(() => (chosen ? [chosen] : null), data.operators),
    fieldsForm("declarația", "390", month, [["rectifying", "Rectificativă", "check"]], data.fields, reload));
}

/** The two checks of partners in VIES: the chosen one and all of them. */
async function viesBar(chosen, all) {
  const { enabled } = await book("GET", "/vies");
  const results = el("div", { class: "vies" });
  const check = async (operators) => {
    // A partner with two kinds of operation is asked about once.
    const partners = [...new Map(operators.map((o) => [`${o.country} ${o.code}`, o])).values()];
    const rows = [];
    const draw = () => results.replaceChildren(el("h2", {}, `Verificare VIES: ${rows.length} din ${partners.length}`),
      grid([{ title: "Țara", show: (r) => r.o.country }, { title: "Cod operator", show: (r) => r.o.code }, { title: "Denumire", show: (r) => r.o.name },
        { title: "Rezultat", show: (r) => (r.error ? el("span", { class: "bad" }, r.error) : r.answer.valid ? "cod valid" : el("span", { class: "bad" }, "cod nevalid")) },
        { title: "Denumire în VIES", show: (r) => r.answer?.name ?? "" }, { title: "Număr de consultare", show: (r) => r.answer?.consultation ?? "" }], rows));
    for (const o of partners) {
      try {
        rows.push({ o, answer: await book("POST", "/vies/check", { country: o.country, code: o.code }) });
      } catch (error) {
        rows.push({ o, error: error.message });
      }
      draw();
    }
  };
  const turn = (on) => async () => {
    await book("PUT", "/vies", { on });
    await reload();
  };
  return el("div", {}, el("div", { class: "bar" },
    button("Verificare VIES", async () => {
      const found = chosen();
      if (!found) return say("Selectați un partener", true);
      await check(found);
    }, { disabled: !enabled }),
    button("Verificare VIES toți", () => check(all), { disabled: !enabled || !all.length }),
    ...(app.user.admin ? [button(enabled ? "Opresc verificarea VIES" : "Pornesc verificarea VIES", turn(!enabled))] : [])),
  el("p", { class: "note" }, enabled
    ? "La VIES se trimit codul de TVA al partenerului și al societății."
    : "Verificarea VIES este oprită: nimic nu se trimite până nu o pornește un Admin."), results);
}

async function declaration301(root, heading) {
  const data = await load(root, heading, "/d301");
  if (!data) return;
  const month = app.declarationMonth;
  const sections = [["", "automat"], ["1", "1 Bunuri"], ["2", "2 Mijloace de transport noi"], ["3", "3 Produse accizabile"], ["5", "4.1 Servicii intracom."], ["4", "4.2 Alte operațiuni (art. 307)"]];
  const numberOf = new Map(data.acquisitions.map((a, i) => [a, i + 1]));
  const section = (a) => el("select", { "aria-label": `Secțiunea ${a.number}`, onchange: guarded(async (e) => {
    await book("PUT", `/declarations/301/${month}`, { [`section:${a.document}`]: e.target.value });
    await reload();
  }) }, ...sections.map(([value, label]) => el("option", { value, selected: (data.fields[`section:${a.document}`] ?? "") === value }, value ? label : `${label} (${a.section})`)));
  show(root, ...heading, monthBar(button("Actualizare date", reload), ...declarationButtons(() => book("GET", `/d301/${month}/xml`), { form: () => [`/d301/${month}/form`], xml: false }), ...(data.acquisitions.length ? [payVat("301")] : [])),
    ...(data.acquisitions.length ? [] : [el("p", { class: "note" }, "Nu există achiziții de la parteneri din alte state în luna aleasă.")]),
    grid([{ title: "Nr. crt.", num: true, show: (a) => numberOf.get(a) }, { title: "Tip operațiune", show: section }, text("Nr. document", "number"), date("Data", "date"),
      text("Furnizor", "partner"), amount("Valoare (valută)", (a) => a.value), text("Tip valută", "currency"), { title: "Curs", num: true, show: (a) => short(a.rate) },
      { title: "Baza TVA (lei)", num: true, show: (a) => lei(a.base) }, { title: "TVA (lei)", num: true, show: (a) => lei(a.vat) }], data.acquisitions),
    // Without a code of its own for these acquisitions, the file takes that of the company.
    fieldsForm("alte informații", "301", month, [
      ["aic_code", "Cod pentru AIC"], ["registered", "Calitatea", [["", "Înregistrat pentru achiziții intracomunitare"], ["0", "Neînregistrat"]]],
      ["rectifying", "Rectificativă", "check"],
    ], { ...data.fields, aic_code: data.fields.aic_code || app.firm.tax_code.replace(/\D/g, "") }, reload));
}

/** The month that a page of a quarter opens on: the last one of the quarter that is over. */
const lastQuarter = () => {
  const [year, month] = newDate().split("-").map(Number);
  return iso(new Date(year, month - 1 - ((month - 1) % 3), 0)).slice(0, 7);
};

async function declaration398(root, heading) {
  app.quarterMonth ||= lastQuarter();
  let data;
  const [year, month] = app.quarterMonth.split("-").map(Number);
  // As the reference program, the list of months has the last month of each quarter.
  const when = el("div", { class: "bar" }, choice("Trimestrul", "quarter", [3, 6, 9, 12].map((m) => [String(m), monthNames[m - 1]]), String(Math.ceil(month / 3) * 3)),
    field("Anul", "year", String(year), { inputmode: "numeric", size: 5, maxlength: 4 }), button("Actualizare date", reload), ...declarationButtons(() => book("GET", `/d398/${app.quarterMonth}/xml`), { form: () => [`/d398/${app.quarterMonth}/form`], xml: false }));
  when.addEventListener("change", guarded(async () => {
    const read = values(when);
    if (!/^20\d\d$/.test(read.year)) return say("Anul are patru cifre", true);
    app.quarterMonth = `${read.year}-${read.quarter.padStart(2, "0")}`;
    return reload();
  }));
  try {
    data = await book("GET", `/d398/${app.quarterMonth}`);
  } catch (error) {
    return show(root, ...heading, when, el("p", { class: "bad" }, error.message));
  }
  const period = data.to.slice(0, 7);
  const save = async (fields) => { await book("PUT", `/declarations/398/${period}`, fields); await reload(); };
  const eur = (value) => (value ? money(value) : "lipsește cursul");
  const nature = (service) => (service ? "Servicii" : "Bunuri");
  const percentOf = (rate) => rate.replace(/\.00$/, "");
  const plus = (x, y) => (x === null || y === null ? null : ((cents(x) + cents(y)) / 100).toFixed(2));
  const sumOf = (read) => (rows) => money((rows.filter((l) => l.included).reduce((all, l) => all + cents(read(l) ?? "0"), 0) / 100).toFixed(2));
  const column = (title, read) => ({ title, num: true, show: (l) => (read(l) === null ? eur(null) : money(read(l))), sort: (l) => cents(read(l) ?? "0"), total: sumOf(read) });
  const lines = el("div");
  const rate = (l) => (l.currency === "EUR" ? "1" : el("input", { value: l.ecb, size: 8, inputmode: "decimal", "aria-label": `Curs BCE ${l.currency}`, title: `Unități de ${l.currency} pentru 1 EUR, cursul BCE din ${roDate(data.to)}`,
    onchange: guarded((e) => save({ [`ecb:${l.currency}`]: e.target.value.trim() })) }));
  const list = (country) => {
    const shown = data.lines.filter((l) => !country || l.country === country);
    lines.replaceChildren(grid([{ title: "Nr. crt.", num: true, show: (l) => data.lines.indexOf(l) + 1, sort: (l) => data.lines.indexOf(l) }, { title: "Țara dest.", show: (l) => l.country }, { title: "Tip prest.", show: (l) => nature(l.service) },
      text("Moneda", "currency"), { title: "Tip rată TVA", show: (l) => (l.standard ? "Standard" : "Redusă") }, { title: "% TVA", num: true, show: (l) => percentOf(l.rate) },
      { ...column("Bază TVA valută", (l) => l.base), total: undefined }, { ...column("TVA valută", (l) => l.vat), total: undefined }, { ...column("Total valută", (l) => plus(l.base, l.vat)), total: undefined },
      column("Bază TVA (lei)", (l) => l.base_lei), column("TVA (lei)", (l) => l.vat_lei), column("Total (lei)", (l) => plus(l.base_lei, l.vat_lei)),
      { title: "Curs trim. BCE relativ la EUR", num: true, show: rate },
      column("Bază TVA declarație (€)", (l) => l.base_eur), column("TVA declarație (€)", (l) => l.vat_eur), column("Total declarație (€)", (l) => plus(l.base_eur, l.vat_eur)),
      { title: "Preluat", box: true, show: (l) => tick(`Preluat ${l.country} ${l.rate} ${l.currency}`, l.included, (e) => save({ [l.key]: e.target.checked ? "0" : "1" })) }], shown, { total: shown }));
  };
  const journal = () => printSheet(el("article", {}, el("h2", {}, "Jurnalul servicii One Stop Shop"), el("p", {}, `${app.firm.name}, ${roDate(data.from)} - ${roDate(data.to)}`),
    grid([date("Data", "date"), text("Document", "number"), text("Client", "customer"), text("Țara", "country"), { title: "Tip", show: (e) => nature(e.service) }, { title: "Cota", num: true, show: (e) => percentOf(e.rate) },
      text("Moneda", "currency"), amount("Bază", (e) => e.base), amount("TVA", (e) => e.vat), { title: "Bază EUR", num: true, show: (e) => eur(e.base_eur) }, { title: "TVA EUR", num: true, show: (e) => eur(e.vat_eur) },
      amount("Încasat", (e) => e.paid), { title: "Data încasării", show: (e) => (e.paid_on ? roDate(e.paid_on) : "") }], data.journal)));
  const head = el("div", { class: "bar stay oss" },
    choice("Țara", "country", [["", "Toate țările"], ...[...new Set(data.lines.map((l) => l.country))].map((c) => [c, c])], ""),
    // Only a business from outside the Union files under the other schemes.
    choice("Schema", "scheme", [["1", "Declarație UNION"]], "1"),
    el("label", { class: "check", title: "Societatea este interfața electronică ce facilitează livrările" }, el("input", { type: "checkbox", checked: data.fields.e_int === "1", onchange: guarded((e) => save({ e_int: e.target.checked ? "1" : "0" })) }), "Interf. electronică"),
    el("label", {}, "Cod de înregistrare TVA", el("input", { value: data.fields.vat_code || app.firm.tax_code.replace(/\D/g, ""), inputmode: "numeric", onchange: guarded((e) => save({ vat_code: e.target.value.trim() })) })),
    button("Jurnalul servicii One Stop Shop", journal));
  head.querySelector("[name=country]").addEventListener("change", (event) => list(event.target.value));
  list("");
  return show(root, ...heading, when, head,
    el("p", { class: "note" }, `Trimestrul ${roDate(data.from)} - ${roDate(data.to)}. Regimul UE (art. 314-315), livrări și prestări din România.`),
    ...notices(data.notices), lines,
    fieldsForm("corecțiile", "398", period, [["corrections", "Corecții la trimestre anterioare: țara, ultima lună și suma în EUR, separate prin „;” (DE 2025-09 -12,50; IT 2025-12 4,80)"]], data.fields, reload));
}

export const declarationTabs = {
  return: ["Decont 300", return300],
  d301: ["Decont 301", declaration301],
  d394: ["D394", declaration394],
  d390: ["D390", declaration390],
  d398: ["One Stop Shop", declaration398],
};
