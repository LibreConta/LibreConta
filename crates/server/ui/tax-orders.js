// `Tipărire OP-FV`: the orders of payment and the cash slips of taxes, from any declaration, with
// their printed form and the list of those that were made.
import { tabBar } from "./panel.js";
import { preview } from "./printing.js";
import { app, ask, book, button, cents, choice, el, field, grid, iso, money, query, roDate, say, short, text, today, typed, values, newDate } from "./ui.js";

const grouped = (iban) => iban.replace(/(.{4})(?=.)/g, "$1 ");
const kindName = { OP: "Ordin de plată", FV: "Foaie de vărsământ" };
const address = () => [app.firm.address, app.firm.city, app.firm.county].filter(Boolean).join(", ");

/** The usual form of an order, or of a cash slip with its receipt. */
function paper(o) {
  const cash = o.kind === "FV";
  const row = (...cells) => el("tr", {}, ...cells.map(([title, value, span = 1]) => el("td", { colspan: span }, el("small", {}, title), el("div", {}, value || "\u00a0"))));
  const form = (title) => el("section", { class: "slip order" }, el("h2", {}, title), el("table", {}, el("tbody", {},
    row(["Numărul", o.number], ["Data emiterii", roDate(o.date)]),
    row([cash ? "Am depus suma (lei)" : "Plătiți suma (lei)", money(o.amount)], ["adică", o.words]),
    row([cash ? "Depunător" : "Plătitor", app.firm.name], ["Cod de identificare fiscală", app.firm.tax_code]),
    row(["Adresa", address(), 2]),
    ...(cash ? [] : [row(["Cont IBAN plătitor", grouped(o.payer_iban)], ["De la", o.payer_bank])]),
    row(["Beneficiar", o.beneficiary], ["Cod de identificare fiscală", o.beneficiary_code]),
    row(["Cont IBAN beneficiar", grouped(o.beneficiary_iban)], ["La", o.beneficiary_bank]),
    row(["Nr. de evidență a plății", o.evidence, 2]),
    row(["Reprezentând", o.details, 2]),
    cash ? row(["Semnătura depunătorului", ""], ["Semnătura casierului și ștampila", ""]) : row(["Semnătura plătitorului", ""], ["Data primirii și ștampila băncii", ""]))));
  return cash ? [form(kindName.FV), form("Chitanță pentru depunător")] : [form(kindName.OP)];
}

/** What a declaration proposes, as an order that can be printed and kept. */
const proposal = (o, source, month) => ({
  kind: "OP", number: "", date: o.date, source, month, codes: o.lines.map((l) => l.code).join(", "), payer_iban: o.payer_iban, payer_bank: o.payer_bank,
  beneficiary: o.key === "" || o.key === "480" ? "Bugetul general consolidat" : "Bugetul de stat", beneficiary_code: o.payer_code,
  beneficiary_iban: o.beneficiary_iban, beneficiary_bank: o.beneficiary === "Trezorerie" ? "" : o.beneficiary, amount: o.amount, details: o.details,
  evidence: o.lines.length === 1 ? o.lines[0].evidence : "", words: o.words, key: o.key, derived: o.derived, due: o.due, lines: o.lines,
});

/** The proposed orders on the page, as the bank or the treasury takes them. */
export function orderSheets(made) {
  const printed = el("div", { class: "printout paper" });
  const draw = (kind) => printed.replaceChildren(...made.flatMap((o) => {
    const [first, ...others] = paper({ ...proposal(o, "", ""), kind });
    // As on the timesheet, the values can be written over before printing. Nothing is saved.
    for (const cell of first.querySelectorAll("td > div")) cell.contentEditable = "plaintext-only";
    first.append(el("table", {}, el("thead", {}, el("tr", {}, ...["Cod", "Obligație", "Suma", "Nr. de evidență"].map((t) => el("th", {}, t)))),
      el("tbody", {}, ...o.lines.map((l) => el("tr", {}, ...[l.code, l.name, money(l.amount), l.evidence].map((c) => el("td", {}, c)))))));
    return [first, ...others];
  }));
  draw("OP");
  return el("div", {}, el("div", { class: "bar" }, button("Ordine de plată (bancă)", () => draw("OP")), button("Foi de vărsământ (numerar)", () => draw("FV"))), printed);
}

/** `Lista OP-uri`: what was made in a period. */
async function list(slot, source, load) {
  const year = newDate().slice(0, 4);
  const span = { from: `${year}-01-01`, to: `${year}-12-31` };
  const table = el("div");
  let ticked = new Set();
  let rows = [];
  let current = null;
  const chosen = () => (ticked.size ? rows.filter((o) => ticked.has(o.id)) : current ? [current] : []);
  const some = (work) => async () => {
    if (!chosen().length) return say("Selectați un ordin din listă", true);
    await work(chosen());
  };
  const draw = async () => {
    rows = (await book("GET", `/tax-orders${query({ ...span, source })}`)).orders;
    ticked = new Set();
    current = null;
    table.replaceChildren(grid([{ title: "Ok", show: (o) => el("input", { type: "checkbox", "aria-label": `Ordinul ${o.number}`, onchange: (e) => (e.target.checked ? ticked.add(o.id) : ticked.delete(o.id)) }) },
      text("Tip", "kind"), text("Nr. doc.", "number"), { title: "Data", show: (o) => roDate(o.date), sort: (o) => o.date }, { title: "Suma", num: true, show: (o) => money(o.amount), sort: (o) => cents(o.amount) },
      text("Explicație", "details"), text("Beneficiar", "beneficiary"), { title: "Cont", show: (o) => grouped(o.beneficiary_iban) }, text("Declarația", "source")], rows, { remember: (o) => { current = o; }, aside: true }));
  };
  const period = el("div", { class: "bar" }, field("De la", "from", span.from, { type: "date" }), field("până la", "to", span.to, { type: "date" }));
  period.addEventListener("change", () => { Object.assign(span, values(period)); draw().catch((e) => say(e.message, true)); });
  slot.replaceChildren(period, table, el("div", { class: "bar" },
    button("Preluare OP/FV curent", some(async ([o]) => load(o))),
    button("Tipărire", some(async (orders) => preview("Ordine de plată", () => [el("div", { class: "printout" }, ...orders.flatMap(paper))]))),
    button("Tipărire borderou OP/FV", some(async (orders) => preview("Borderou ordine de plată", () => [el("p", {}, `${app.firm.name}, cod fiscal ${app.firm.tax_code}`), el("h2", {}, "Borderou OP / FV"),
      el("table", { class: "register" }, el("thead", {}, el("tr", {}, ...["Tip", "Nr.", "Data", "Beneficiar", "Cont beneficiar", "Explicație", "Suma"].map((t, at) => el("th", { class: at === 6 ? "num" : "" }, t)))),
        el("tbody", {}, ...orders.map((o) => el("tr", {}, ...[o.kind, o.number, roDate(o.date), o.beneficiary, grouped(o.beneficiary_iban), o.details, money(o.amount)].map((c, at) => el("td", { class: at === 6 ? "num" : "" }, c)))),
          el("tr", { class: "whole" }, el("td", { colspan: 6 }, "Total"), el("td", { class: "num" }, money((orders.reduce((s, o) => s + cents(o.amount), 0) / 100).toFixed(2))))))]))),
    button("Șterg", some(async (orders) => {
      if (!(await ask(orders.length === 1 ? `Ștergeți ordinul ${orders[0].number}?` : `Ștergeți cele ${orders.length} ordine alese?`))) return;
      for (const from of new Set(orders.map((o) => o.source))) await book("POST", "/tax-orders/removal", { source: from, ids: orders.filter((o) => o.source === from).map((o) => o.id) });
      await draw();
    }))));
  await draw();
}

/**
 * The window of the orders of one declaration. `lines` are the obligations that its screen has
 * ticked; without them the declaration itself says what is due.
 */
export async function taxOrderWindow(source, month, lines = null) {
  const date = newDate();
  const made = lines ? await book("POST", "/payment-orders/chosen", { source, month, date, lines }) : await book("GET", `/payment-orders${query({ source, month, date })}`);
  const { next } = await book("GET", `/tax-orders${query({ from: `${date.slice(0, 4)}-01-01`, to: `${date.slice(0, 4)}-12-31`, source })}`);
  const orders = made.map((o, at) => ({ ...proposal(o, source, month), number: String(next + at) }));
  const slot = el("div");
  let at = 0;
  const { firm } = app;
  const accounts = [[firm.iban_1, firm.bank_1], [firm.iban_2, firm.bank_2]].filter(([iban]) => iban);
  const edit = () => {
    const o = orders[at];
    const form = el("form", { class: "form" },
      ...(orders.length > 1 ? [choice("Contul bugetar", "which", orders.map((p, n) => [String(n), `${p.key || "5503 (contul unic)"}: ${money(p.amount)} lei`]), String(at))] : []),
      choice("Tip", "kind", Object.entries(kindName).map(([k, name]) => [k, `${k} - ${name}`]), o.kind),
      field("Nr. doc.", "number", o.number), field("Data", "date", o.date, { type: "date" }), field("Suma", "amount", short(o.amount, 2), { inputmode: "decimal" }),
      field("IBAN plătitor", "payer_iban", o.payer_iban, { list: "own-ibans" }), field("Banca plătitorului", "payer_bank", o.payer_bank),
      field("Beneficiar", "beneficiary", o.beneficiary), field("Cod fiscal", "beneficiary_code", o.beneficiary_code), field("Cont (IBAN trezorerie)", "beneficiary_iban", o.beneficiary_iban), field("Trezoreria", "beneficiary_bank", o.beneficiary_bank),
      field("Nr. de evidență a plății", "evidence", o.evidence, { inputmode: "numeric", maxlength: "23" }), el("label", { class: "wide" }, "Explicație", el("input", { name: "details", value: o.details, autocomplete: "off" })),
      el("datalist", { id: "own-ibans" }, ...accounts.map(([iban, bank]) => el("option", { value: iban }, bank))));
    const read = () => {
      const { which: _, ...v } = values(form);
      Object.assign(o, v, { amount: typed(v.amount) });
    };
    form.addEventListener("submit", (e) => e.preventDefault());
    form.addEventListener("change", (e) => {
      if (e.target.name === "payer_iban") form.querySelector("[name=payer_bank]").value = accounts.find(([iban]) => iban === e.target.value)?.[1] ?? form.querySelector("[name=payer_bank]").value;
      if (e.target.name !== "which") return;
      read();
      at = Number(e.target.value);
      edit();
    });
    const save = async () => {
      read();
      const { derived: _, due: __, lines: ___, words: ____, ...sent } = o;
      const kept = await book(o.id ? "PUT" : "POST", "/tax-orders", sent);
      Object.assign(o, kept, { key: o.key, derived: false });
      return o;
    };
    slot.replaceChildren(...(o.derived ? [el("p", { class: "note" }, "Contul este format din codul trezoreriei și contul bugetar. Verificați-l în lista de pe anaf.ro înainte de prima plată.")] : []),
      ...(o.due ? [el("p", { class: "note" }, `Scadență: ${roDate(o.due)}. Obligații: ${o.lines.map((l) => `${l.code} ${l.name}, ${money(l.amount)} lei`).join("; ")}.`)] : []), form,
      el("div", { class: "bar" },
        button("Tipărire", async () => { const kept = await save(); edit(); preview(`${kindName[kept.kind]} ${kept.number}`, () => [el("div", { class: "printout" }, ...paper(kept))]); }, { class: "main" }),
        button("_Salvez", async () => { const kept = await save(); edit(); say(`Ordinul ${kept.number} a fost salvat`); }),
        ...(orders.length > 1 ? [button("Tipărire toate", async () => {
          for (at = 0; at < orders.length; at += 1) { edit(); await saveCurrent(); }
          at = 0;
          edit();
          preview("Ordine de plată", () => [el("div", { class: "printout" }, ...orders.flatMap(paper))]);
        })] : [])));
    saveCurrent = save;
  };
  let saveCurrent = null;
  const pages = { print: async () => edit(), list: () => list(slot, source, (o) => { orders.splice(0, orders.length, { ...o, key: null, lines: [] }); at = 0; return choose("print"); }) };
  const tabs = el("div");
  const choose = async (page) => {
    tabs.replaceChildren(tabBar([["print", "Tipărire"], ["list", "Lista OP-uri"]], page, choose));
    await pages[page]();
  };
  const close = () => dialog.remove();
  const dialog = el("dialog", { class: "panel tax-order", onclose: close }, el("h2", {}, "Tipărire OP-FV"), tabs, slot, el("div", { class: "bar" }, button("Renunț", close)));
  document.body.append(dialog);
  await choose("print");
  dialog.showModal();
}
