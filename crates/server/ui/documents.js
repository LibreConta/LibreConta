// Purchases and sales: one screen with the headers, the lines of one document and its payments.
import { panel } from "./common.js";
import { periodFields } from "./report.js";
import { chooseProject } from "./goods.js";
import { chooseBefore, chooseLot, choosesStock, chosenText } from "./lots.js";
import { noteOnChoice, partnerNotes, restricted, stockNotes } from "./hover.js";
import { articleByName, itemSearch, partnerSearch, stornoPanel } from "./sales-tools.js";
import { shopOrders, supplierWarning } from "./online.js";
import { lockColumn } from "./icons.js";
import { barcodeField, evaluate, documentTools, offerDeferrals, quantityKeys } from "./trade-tools.js";
import { table as plainTable } from "./panel.js";
import { amount, app, ask, book, button, cents, check, choice, date, decimal, el, entryGrid, field, flag, grid, guarded, idOrNull, ifAny, iso, lookup, money, newDate, nameColumn, nameOf, open, percent, period, query, refresh, detailsButton, quickSearch, sided, roDate, say, short, show, text, typed, values, withHeaders, optionData, must } from "./ui.js";

const receipts = [["B", "Bon de casă"], ["A", "Aviz de însoțire"], ["C", "Bon de casă cu cod fiscal"]];
const margin = [["U", "Servicii art. 311"], ["H", "Bunuri second-hand art. 312"], ["n", "Neimpozabile"]];
// A document without a letter is an invoice.
const typeList = (list) => [["", "Factură"], ...list.map(([code, name]) => [code, `${code} - ${name}`])];

const sides = {
  in: {
    title: "Intrări", long: "Intrări (facturi & bonuri de casă & avize)", partners: "/suppliers", partner: "Furnizor", usable: "purchasable", account: "account",
    pay: "_Plată...", payments: "plățile",
    types: typeList([...receipts, ["T", "Taxare inversă"], ["e", "Exceptate de la AMEF"], ...margin,
      ["O", "Borderou de achiziții"], ["Z", "File de carnete de comercializare"], ["R", "Contracte"], ["M", "Factură simplificată"],
      ["L", "Emisă în numele furnizorului"], ["P", "Fără drept de deducere parțial (pro-rata)"], ["I", "Fără drept de deducere integral (pro-rata)"]]),
  },
  out: {
    title: "Ieșiri", long: "Ieșiri (facturi & bonuri de casă & avize)", partners: "/customers", partner: "Client", usable: "sellable", account: "income_account",
    pay: "Înca_sare...", payments: "încasările",
    types: typeList([...receipts, ["f", "Factură cu bon fiscal"], ["T", "Taxare inversă"], ["e", "Exceptate de la AMEF"],
      ["S", "Scutit cu drept de deducere"], ["d", "Scutit, art. 294 (5) c și d"], ...margin,
      ["M", "Factură simplificată"], ["L", "Emisă de client"]]),
  },
};

// The types that never wait for the payment, whatever the company applies.
export const noCashVat = ["A", "T", "S", "D", "d", "U", "H", "n", "N", "E", "O", "Z", "W", "X", "Y", "s"];
// Purchases whose new lines start at 0% VAT, as in the reference program.
const untaxedPurchases = ["U", "H", "n", "O", "Z", "R"];

const plusDays = (day, days) => {
  const [y, m, d] = day.split("-").map(Number);
  return iso(new Date(y, m - 1, d + days));
};
const decimalNumber = (text) => Number(text.replace(/\s/g, "").replace(",", "."));

/** The kinds of invoices that the sales filter of the reference program offers. */
const invoiceKinds = [
  ["cash_vat", "Cu TVA la încasare", (d) => d.cash_vat], ["normal", "Fără TVA la încasare", (d) => !d.cash_vat],
  ["sent", "e-Facturi trimise", (d) => Boolean(d.spv_id)], ["mailed", "Trimise pe e-mail", (d, marks) => Boolean(marks[d.id]?.mailed)],
  ["not_mailed", "Netrimise pe e-mail", (d, marks) => !marks[d.id]?.mailed],
];
/** What stands before the last digits of a number. */
const seriesOf = (number) => number.replace(/\d+$/, "").trim();

/** The documents that the window of "Filtrare" leaves in a list; `unpaid` reads what is open. */
export const narrowed = (rows, state, unpaid, marks = {}) => rows.filter((d) => (!state.partner || d.partner === Number(state.partner))
  && (!state.validated || d.validated === (state.validated === "true")) && (!state.due || (d.due ?? d.date) <= state.due)
  && (!state.unpaid || Number(unpaid(d)) !== 0) && (state.type === undefined || d.type === state.type)
  && (!state.category || invoiceKinds.find(([key]) => key === state.category)[2](d, marks))
  && (state.series === undefined || seriesOf(d.number) === state.series));

/** The window of "Filtrare" of the purchases and sales, with what the reference program asks in it. */
export function documentFilter(state, { direction, partners, types, listed }) {
  const incoming = direction === "in";
  const span = { from: app.from, to: app.to };
  const form = el("form", { class: "form" },
    el("div", { class: "bar wide" }, periodFields(span, () => {})),
    choice("Stare", "validated", [["", "Validate și nevalidate"], ["true", "Validate"], ["false", "Nevalidate"]], state.validated ?? ""),
    field(incoming ? "Intrări scadente la" : "Ieșiri scadente la", "due", state.due ?? "", { type: "date" }),
    check(incoming ? "Intrări neachitate" : "Ieșiri neîncasate", "unpaid", Boolean(state.unpaid)),
    // "*" is every type; the empty one is the ordinary invoice.
    choice("Tipul documentului", "type", [["*", "Toate tipurile"], ...types.map(([code, name]) => [code, name || "Factură"])], state.type ?? "*"),
    choice(incoming ? "Furnizor" : "Client", "partner", [["", incoming ? "Toți furnizorii" : "Toți clienții"], ...partners.map((p) => [String(p.id), `${p.code} ${p.name}`])], state.partner ?? ""),
    ...(listed && !incoming ? [
      choice("Facturi", "category", [["", "Toate facturile"], ...invoiceKinds.map(([key, title]) => [key, title])], state.category ?? ""),
      choice("Seria", "series", [["*", "Toate seriile"], ...[...new Set(listed.map((r) => seriesOf(r.number)))].sort().map((s) => [s, s || "Fără serie"])], state.series ?? "*"),
    ] : []));
  const apply = async (wanted) => {
    Object.assign(state, wanted);
    Object.assign(app, span);
    dialog.close();
    await open(app.screen);
  };
  const dialog = panel("Filtrare", form, el("div", { class: "bar" },
    button("_Accept", () => {
      const v = values(form);
      const series = v.series === "*" ? undefined : v.series;
      return apply({ validated: v.validated, due: v.due, unpaid: v.unpaid, type: v.type === "*" ? undefined : v.type, partner: v.partner, category: v.category ?? "", series });
    }, { class: "main" }),
    button("Fără filtru", () => apply({ validated: "", due: "", unpaid: false, type: undefined, partner: "", category: "", series: undefined })),
    button("_Renunț", () => dialog.close())));
}

async function documents(root, direction) {
  const side = sides[direction];
  const state = app.documents[direction];
  const [partners, agents, itemTypes, items, warehouses, activities, projects] = await Promise.all(
    [side.partners, "/agents", "/item-types", "/items", "/warehouses", "/groups/activities", "/groups/projects"].map((path) => book("GET", path)));
  const [listed, marks] = await Promise.all([book("GET", `/documents${query({
    direction, from: app.from, to: app.to,
    ...(state.partner && { partner: state.partner }), ...(state.validated && { validated: state.validated }),
  })}`), book("GET", `/document-marks${query({ direction })}`)]);
  const rows = narrowed(listed, state, (d) => d.unpaid, marks);
  root.filtering = () => documentFilter(state, { direction, partners, types: side.types, listed });
  // One document is always the current one, as in every table of the reference program.
  let current = rows.find((d) => d.id === state.id) ?? rows.at(-1) ?? null;
  let selectedLine = null;
  const names = await book("GET", `/line-names${query({ direction })}`);
  const followed = new Set(app.options.lot_tracking && !restricted() ? (await book("GET", "/goods/item-flags")).filter((f) => f.lots).map((f) => f.item) : []);
  const byKind = (kind) => warehouses.filter((w) => w.kind === kind);
  const [levels, partnerNote] = await Promise.all([book("GET", "/stock/current").catch(() => []), partnerNotes(side.partners.slice(1))]);
  const stockNote = stockNotes(levels, warehouses);
  const moved = app.options.items_with_movement && direction === "out" ? await book("GET", "/stock/current?moved=true").catch(() => []) : [];
  // The column "Repartizat" shows once a purchase of the list has associated costs.
  const distributed = new Map(direction === "in" && !restricted() ? Object.entries(await book("GET", "/distributed-costs")) : []);
  const shared = rows.some((d) => Number(distributed.get(String(d.id))));
  const ticked = new Set();
  const holder = el("div", { class: "holder" });
  const detail = el("div");
  const paid = el("aside", { class: "details" });
  let showPaid = () => {};
  const reload = () => open(app.screen);
  const cancel = () => button("_Renunț", () => holder.replaceChildren());
  const save = (work) => button("_Salvez", work, { class: "main" });
  /** Reloads and shows one document, or says why it is not on the screen. */
  const showSaved = async (saved, message) => {
    state.id = saved.id;
    await reload();
    const outside = saved.date < app.from || saved.date > app.to;
    say(outside ? `${message}, dar data lui nu este în intervalul afișat` : message);
  };

  const editHeader = async (doc) => {
    const extra = doc ? await book("GET", `/documents/${doc.id}/extra`) : { receipts: 0, ref_rate: null };
    const billsExcise = direction === "out" && !restricted();
    const excise = doc && billsExcise ? await book("GET", `/documents/${doc.id}/excise`) : { debit: "", credit: "", amount: "0.00" };
    const exciseShown = cents(excise.amount) ? excise.amount : "";
    // A new sale starts with the type of the chosen one, as in the reference program.
    const h = doc ?? { type: direction === "out" && current && current.type !== "D" ? current.type : "", number: "", partner: null, cash_vat: app.options.cash_vat, date: newDate(), due: app.options.due_working_days ? "" : newDate(), spv_id: "", document_date: null, notes: "", agent: null };
    const form = el("form", { class: "form" });
    const code = field("Cod", "code", doc?.partner_code ?? "", { readonly: true });
    let typedNumber = false;
    // TVA I follows the company, or for a purchase also the checked supplier.
    const cashVat = () => {
      const v = values(form);
      const box = form.querySelector("[name=cash_vat]");
      if (noCashVat.includes(v.type)) {
        box.checked = false;
      } else if (v.partner && v.date) {
        guarded(async () => {
          box.checked = (await book("GET", `/partner-defaults${query({ partner: v.partner, date: v.date })}`)).cash_vat;
          if (direction === "in" && !doc) await supplierWarning(v.partner);
        })();
      } else {
        box.checked = app.options.cash_vat;
      }
    };
    const partnerChanged = () => {
      const v = values(form);
      const chosen = partners.find((p) => p.id === Number(v.partner));
      code.querySelector("input").value = chosen?.code ?? "";
      // Working days are counted by the program when the document is saved.
      // A purchase recorded late is due from the date of its document, as in the reference program.
      const since = (direction === "in" && v.document_date) || v.date;
      if (v.date) form.querySelector("[name=due]").value = app.options.due_working_days ? "" : plusDays(since, chosen?.due_days ?? 0);
      if (!doc && chosen && v.date) cashVat();
    };
    // Two dates are asked: this one says when it is needed.
    const written = field("Data document", "document_date", h.document_date ?? "", { type: "date", title: "Data = data înregistrării în contabilitate; Data document = data scrisă pe factură" });
    written.querySelector("input.date").title = written.querySelector("input.under").title;
    const dated = el("span", { class: "dated" }, written, el("small", { class: "note" }, "numai dacă diferă de data înregistrării"));
    form.append(...[
      // A sale of the type D is not offered, but one that has it still opens.
      choice("Tip", "type", direction === "out" && h.type === "D" ? [...side.types, ["D", "D - Scutit, art. 294 (5) a și b"]] : side.types, h.type),
      direction === "in" ? field("Nr. int.", "internal", doc?.internal ?? "", { readonly: true }) : null,
      field("Nr. doc.", "number", h.number, { required: direction === "in" || Boolean(doc) }),
      code,
      must(lookup(side.partner, "partner", partners.filter((p) => p.status !== "blocked" || p.id === h.partner), h.partner)),
      check("TVA I", "cash_vat", h.cash_vat),
      field("Data", "date", h.date, { type: "date", required: true }),
      field("Scadent", "due", h.due, { type: "date" }),
      field("ID încărcare SPV", "spv_id", h.spv_id),
      dated,
      field("Informații suplimentare", "notes", h.notes),
      ...ifAny(agents, () => lookup("Agent", "agent", agents, h.agent)),
      direction === "out" ? field("Nr. bonuri", "receipts", extra.receipts || (h.type === "B" ? "1" : ""), { inputmode: "numeric" }) : null,
      direction === "out" ? field("Curs ref.", "ref_rate", extra.ref_rate ? short(extra.ref_rate, 4) : "", { inputmode: "decimal" }) : null,
      // Only when excise is billed: it is part of the prices, the entry moves it.
      billsExcise ? field("Cont debit accize", "excise_debit", excise.debit, { list: "account-list", placeholder: "ex. 635" }) : null,
      billsExcise ? field("Cont credit accize", "excise_credit", excise.credit, { list: "account-list", placeholder: "ex. 446" }) : null,
      billsExcise ? field("Accize", "excise", exciseShown, { inputmode: "decimal", oninput: (e) => {
        for (const name of ["excise_debit", "excise_credit"]) form.querySelector(`[name=${name}]`).required = Boolean(Number(typed(e.target.value)));
      } }) : null,
      el("div", { class: "bar" }, save(async () => {
        const v = values(form);
        const saved = await book(doc ? "PUT" : "POST", doc ? `/documents/${doc.id}` : "/documents", {
          // A number that is only proposed is given again when the sale is saved.
          direction, type: v.type, number: direction === "in" || doc || typedNumber ? v.number : "", partner: Number(v.partner), cash_vat: v.cash_vat, date: v.date,
          due: v.due || null, spv_id: v.spv_id, document_date: v.document_date || null, notes: v.notes, agent: idOrNull(v.agent),
        });
        const receipts = Number(v.receipts || 0);
        const rate = v.ref_rate ? v.ref_rate.replace(",", ".") : null;
        if (!saved.validated && (receipts !== extra.receipts || rate !== (extra.ref_rate ? short(extra.ref_rate, 4) : null))) {
          await book("PUT", `/documents/${saved.id}/extra`, { receipts, ref_rate: rate });
        }
        const billed = { debit: v.excise_debit ?? "", credit: v.excise_credit ?? "", amount: v.excise ? typed(v.excise) : "0.00" };
        if (!saved.validated && billsExcise && (billed.debit !== excise.debit || billed.credit !== excise.credit || cents(billed.amount) !== cents(excise.amount))) {
          await book("PUT", `/documents/${saved.id}/excise`, billed);
        }
        // A purchase of an earlier month goes to the regularisations of the VAT return.
        const late = direction === "in" && saved.document_date && saved.document_date.slice(0, 7) < saved.date.slice(0, 7) && app.settings.vat !== "none";
        await showSaved(saved, `Documentul ${saved.number} a fost salvat${late ? ". Data documentului este dintr-o lună anterioară: factura intră la regularizările decontului 300, iar o achiziție din UE în declarația 390 a lunii documentului" : ""}`);
      }), cancel()),
    ].filter(Boolean));
    form.querySelector("[name=partner]").addEventListener("change", partnerChanged);
    // The reference program says it as soon as the partner is chosen, with what is known about it.
    form.querySelector("[name=partner]").addEventListener("change", (e) => {
      const chosen = partners.find((p) => p.id === Number(e.target.value));
      if (chosen?.status !== "warning") return;
      const dialog = panel("Avertizare", el("p", { class: "pre" }, [`Ați ales să fiți avertizat la operarea acestui ${side.partner.toLocaleLowerCase("ro")}.`, partnerNote(chosen.id), chosen.notes].filter(Boolean).join("\n")),
        el("div", { class: "bar" }, button("_OK", () => dialog.close(), { class: "main" })));
    });
    // The due date of a saved sale stays when its date changes.
    if (!doc || direction === "in") form.querySelector("[name=date]").addEventListener("change", partnerChanged);
    if (direction === "in") form.querySelector("[name=document_date]").addEventListener("change", partnerChanged);
    if (!doc) form.querySelector("[name=type]").addEventListener("change", cashVat);
    if (direction === "out") {
      // One receipt is proposed for a receipt sale.
      const type = form.querySelector("[name=type]");
      type.addEventListener("change", () => {
        const receipts = form.querySelector("[name=receipts]");
        if (type.value === "B" && !receipts.value) receipts.value = "1";
        if (type.value !== "B" && !extra.receipts) receipts.value = "";
      });
    }
    if (direction === "out" && !doc) {
      // The number follows the type and the year until the user types one. Receipts are
      // numbered apart from invoices, and a delivery note has none proposed.
      const number = form.querySelector("[name=number]");
      let asked = 0;
      const propose = guarded(async () => {
        const turn = ++asked;
        const v = values(form);
        if (typedNumber || !v.date) return;
        const proposed = await book("GET", `/sale-number${query({ type: v.type, date: v.date })}`);
        if (typedNumber || turn !== asked) return;
        number.value = proposed;
        // Without a number to propose, the user types one.
        number.required = !proposed;
        if (document.activeElement === number) number.select();
      });
      number.addEventListener("input", () => { typedNumber = Boolean(number.value); });
      for (const name of ["type", "date"]) form.querySelector(`[name=${name}]`).addEventListener("change", propose);
      propose();
    }
    // A validated sale keeps only the due date open.
    if (doc?.validated) for (const input of form.querySelectorAll("input:not([name=due]), select")) input.disabled = true;
    if (!doc?.validated) form.prepend(partnerSearch(form.querySelector("[name=partner]"), partners, direction));
    // The list of the types is as wide as the word of an invoice needs, and shows that it is a list.
    // Tab goes from the number to the code, so the type is reached before "Salvez".
    form.querySelector("[name=type]").dataset.room = "150";
    form.querySelector("[name=type]").closest("label").dataset.stop = "last";
    noteOnChoice(form.querySelector("[name=partner]"), partnerNote);
    holder.replaceChildren(form);
    const first = form.querySelector(doc?.validated ? "[name=due]" : "[name=number]");
    first.focus();
    if (!doc) first.select?.();
  };

  /** What the reference program says after a line: the stock after a sale, the last prices after a purchase. */
  const aboutArticle = async (article) => {
    if (direction === "out") return stockNotes(await book("GET", "/stock/current").catch(() => []), warehouses)(article.id);
    const receipts_ = (await book("GET", `/last-receipts${query({ item: article.id })}`).catch(() => [])).filter((r) => r.source === "Intrare").slice(0, 4);
    return receipts_.length ? ["Ultimele prețuri de achiziție:", ...receipts_.map((r) => `${short(r.price, 2)} / ${article.unit}, ${roDate(r.date)}, ${r.partner}`)].join("\n") : "";
  };

  const editLine = (line, lines) => {
    const usable = itemTypes.filter((t) => t[side.usable]);
    const untaxed = direction === "out" && current.type === "T";
    const exempt = (direction === "out" ? ["T", "S", "D", "d", "n"] : untaxedPurchases).includes(current.type);
    const last = direction === "in" ? lines.at(-1)?.account ?? app.purchaseAccount ?? "371" : "707";
    const l = line ?? { item_type: null, warehouse: null, item: null, code: "", name: "", unit: "BUC", rate: exempt || app.settings.vat === "none" ? "0.00" : "21.00", quantity: "1.000", price: "0.0000", value: "0.00", vat: "0.00", total: "0.00", deductibility: "", account: last, notes: "", sale_price: null };
    // What the user typed over the computed amounts.
    let typedOver = line ? { total: line.total, vat: line.vat } : {};
    const form = el("form", { class: "form" });
    const input = (name) => form.querySelector(`[name=${name}]`);
    const chosenItem = () => items.find((i) => i.id === Number(values(form).item) && i.item_type === values(form).item_type);
    // The price the program proposed for the chosen item of a sale.
    let offered = null;
    // An answer for older values must not replace a newer one.
    let asked = 0;
    const lineAmounts = async () => {
      const v = values(form);
      const gross = direction === "out" && app.options.prices_from_gross;
      const sent = typedOver;
      const amounts = await book("GET", `/line-amounts${query({ quantity: evaluate(v.quantity), price: v.price || "0", rate: v.rate || "0", untaxed, gross, ...sent })}`);
      // The total that a typed VAT keeps is fixed now, because the price follows the value.
      if (sent.keep_total && typedOver === sent) typedOver = { vat: amounts.vat, total: amounts.total };
      return amounts;
    };
    const preview = guarded(async () => {
      const turn = ++asked;
      const amounts = await lineAmounts();
      if (turn !== asked) return;
      for (const key of ["value", "vat", "total"]) input(key).value = amounts[key];
      const quantity = decimalNumber(evaluate(values(form).quantity));
      if (Object.keys(typedOver).length && quantity) input("price").value = short((Number(amounts.value) / quantity).toFixed(4), 2);
    });
    // Recorded on every key, because Alt+S saves before a change event.
    const over = (name) => ({ inputmode: "decimal", onchange: preview, oninput: () => {
      const value = typed(input(name).value);
      if (name === "vat") typedOver = { ...typedOver, vat: value, ...("total" in typedOver ? {} : { keep_total: true }) };
      else typedOver = { [name]: value };
    } });
    const computed = { inputmode: "decimal", onchange: preview, oninput: () => { typedOver = {}; } };
    const warehouse = lookup("Gestiune", "warehouse", [], null);
    const salePrice = field("Preț vânzare + TVA", "sale_price", l.sale_price === null ? "" : short(l.sale_price, 2), { inputmode: "decimal", placeholder: "din Articole" });
    const item = must(choice("Articol", "item", [], ""));
    const code = field("Cod articol", "code", l.code, { readonly: true });
    const kind = () => usable.find((t) => t.code === input("item_type").value);
    const chosenWarehouse = () => warehouses.find((w) => w.id === Number(values(form).warehouse));
    // The markup belongs to the sale price and shows with it.
    let markup = null;
    const showSalePrice = () => {
      const w = chosenWarehouse();
      // The program finds the account of an article and of a global-value warehouse by itself.
      input("account").required = !kind() && w?.kind !== "value";
      // Also for goods kept at cost, as the reference program: the price then goes to the article.
      salePrice.hidden = !(direction === "in" && w && (w.at_sale_price || w.kind === "value" || w.kind === "quantity"));
      if (markup) markup.hidden = markup.previousElementSibling.hidden = salePrice.hidden;
    };
    // Items go to quantity-value warehouses, free lines to global-value ones.
    const showWarehouses = () => {
      const offered = byKind(kind() ? "quantity" : "value");
      const select = warehouse.querySelector("select");
      const value = select.value || String(l.warehouse ?? "");
      select.replaceChildren(el("option", { value: "" }, ""), ...offered.map((w) => el("option", { value: w.id }, `${w.code} ${w.name}`)));
      select.value = offered.some((w) => String(w.id) === value) ? value : "";
      warehouse.hidden = !kind() && !offered.length;
      showSalePrice();
    };
    // With the option on, a warehouse offers only what moved through it.
    const inStock = (i) => {
      const at = Number(values(form).warehouse || l.warehouse);
      return !app.options.items_with_movement || direction === "in" || !at || moved.some((s) => s.item === i.id && s.warehouse === at);
    };
    const showItem = () => {
      const type = kind();
      item.hidden = code.hidden = !type;
      input("name").readOnly = Boolean(type);
      item.querySelector("select").replaceChildren(el("option", { value: "" }, ""),
        ...items.filter((i) => i.item_type === type?.code && (!i.blocked || i.id === l.item) && inStock(i)).map((i) => el("option", { value: i.id, ...optionData(i) }, `${i.code} ${i.name}`)));
    };
    // The rate of an item priced in currency; the lei price follows it.
    const rate = field("Curs valutar", "fx_rate", "", { inputmode: "decimal" });
    rate.hidden = true;
    let foreign = null;
    rate.querySelector("input").addEventListener("input", () => {
      if (!foreign) return;
      input("price").value = short((foreign * decimalNumber(rate.querySelector("input").value || "0")).toFixed(4), 2);
      offered = { price: input("price").value, others: [] };
      typedOver = {};
      preview();
    });
    // Lei for one unit of an article priced in currency: the reference rate of the invoice,
    // as the reference program takes it, or else the official rate of the day; nothing when neither is known.
    const referenceRate = async (article) => {
      const { ref_rate } = await book("GET", `/documents/${current.id}/extra`);
      if (ref_rate) return ref_rate;
      try {
        return (await book("GET", `/goods/currency-price${query({ item: article.id, date: current.date })}`)).rate;
      } catch {
        return null;
      }
    };
    form.append(...[
      choice("Tip articol", "item_type", [["", "Nedefinit"], ...usable.map((t) => [t.code, `${t.code} ${t.name}`])], l.item_type ?? ""),
      warehouse, item, code,
      field("Denumire articol/serviciu", "name", l.name, { maxlength: 100, required: true }),
      field("UM", "unit", l.unit, { list: "unit-list" }),
      field("TVA %", "rate", short(l.rate), { inputmode: "decimal", onchange: preview, oninput: () => { delete typedOver.vat; delete typedOver.total; } }),
      field("Cantitate", "quantity", short(l.quantity), { ...computed, required: true }),
      field("Preț unitar", "price", short(l.price, 2), { ...computed, list: "offers" }),
      el("datalist", { id: "offers" }),
      rate,
      field("Valoare", "value", l.value, over("value")),
      field("TVA", "vat", l.vat, { ...over("vat"), readonly: untaxed }),
      field("Total", "total", l.total, over("total")),
      direction === "in" ? choice("Nedeductibil", "deductibility", [["", ""], ["I", "I nedeductibil integral"], ["N50", "N50 nedeductibil 50%"]], l.deductibility) : null,
      field("Cont", "account", l.account, { list: "account-list" }),
      salePrice,
      field("Informații suplimentare", "notes", l.notes),
    ].filter(Boolean));
    showItem();
    showWarehouses();
    const choose = (article) => {
      input("item_type").value = article.item_type;
      input("item_type").dispatchEvent(new Event("change"));
      input("item").value = String(article.id);
      input("item").dispatchEvent(new Event("change"));
      input("quantity").select();
    };
    form.prepend(itemSearch(items, usable, side.usable, choose, input("item")));
    input("name").setAttribute("list", "line-names");
    input("name").setAttribute("autocomplete", "off");
    form.append(el("datalist", { id: "line-names" }, ...names.map((n) => el("option", { value: n }))));
    articleByName(form, items, usable, choose);
    // The price with VAT drives the net price, with four decimals.
    const gross = field("Preț unitar cu TVA", "gross", "", { inputmode: "decimal" });
    input("price").parentElement.after(gross);
    gross.addEventListener("input", () => {
      const value = decimalNumber(gross.querySelector("input").value);
      if (!Number.isFinite(value)) return;
      input("price").value = short((value / (1 + decimalNumber(input("rate").value || "0") / 100)).toFixed(4), 2);
      typedOver = {};
      preview();
    });
    // What the four decimals of the net price give back, as in the reference program.
    gross.addEventListener("change", () => {
      const net = decimalNumber(input("price").value);
      if (Number.isFinite(net)) gross.querySelector("input").value = short((net * (1 + decimalNumber(input("rate").value || "0") / 100)).toFixed(4), 2);
    });
    if (direction === "in") {
      // The markup over the purchase price and the sale price with VAT follow each other.
      markup = field("Adaos %", "markup", "", { inputmode: "decimal" });
      salePrice.after(markup);
      const unitMarkup = field("Adaos unitar", "unit_markup", "", { readonly: true });
      markup.before(unitMarkup);
      const factor = () => decimalNumber(input("price").value) * (1 + decimalNumber(input("rate").value || "0") / 100);
      const unit = () => {
        const sale = decimalNumber(input("sale_price").value || "0");
        unitMarkup.querySelector("input").value = sale && factor() ? (sale / (1 + decimalNumber(input("rate").value || "0") / 100) - decimalNumber(input("price").value)).toFixed(2) : "";
      };
      const show_ = () => {
        const sale = decimalNumber(input("sale_price").value || "0");
        markup.querySelector("input").value = sale && factor() ? ((sale / factor() - 1) * 100).toFixed(2) : "";
        unit();
      };
      markup.addEventListener("input", () => { input("sale_price").value = short((factor() * (1 + decimalNumber(markup.querySelector("input").value || "0") / 100)).toFixed(2), 2); unit(); });
      input("sale_price").addEventListener("input", show_);
      input("price").addEventListener("input", show_);
      markup.hidden = unitMarkup.hidden = salePrice.hidden;
      show_();
    }
    quantityKeys(input("quantity"), preview);
    if (l.item) input("item").value = String(l.item);
    if (direction === "out") {
      // As the reference program shows beside a goods line: what is left of each receipt of the article.
      const received = el("div", { class: "wide" });
      form.append(received);
      const showReceived = guarded(async () => {
        const article = chosenItem();
        const place = Number(values(form).warehouse || l.warehouse);
        const rows = article ? await book("GET", `/last-receipts${query({ item: article.id, open: true, ...(place && { warehouse: place }) })}`).catch(() => []) : [];
        // Another article may have been chosen meanwhile.
        if (article?.id !== chosenItem()?.id) return;
        const head = ["Nr. doc.", "Data", "Preț intrare", "Cant. rămasă", "P.V. fără TVA", "P.V. cu TVA"];
        received.replaceChildren(...(rows.length ? [el("h2", {}, `Intrări ${article.name}`),
          plainTable(head, rows.map((r) => [r.number, roDate(r.date), money(short(r.price, 2)), short(r.left), money(short(article.price, 2)), money(short(article.price_with_vat, 2))])),
          el("p", { class: "note" }, `Total: ${short(rows.reduce((s, r) => s + Number(r.left), 0).toFixed(3), 3)} ${article.unit}`)] : []));
      });
      for (const name of ["item_type", "item", "warehouse"]) input(name).addEventListener("change", showReceived);
      showReceived();
    }
    input("warehouse").addEventListener("change", () => {
      const w = chosenWarehouse();
      if (!kind()) input("account").value = w ? w[direction === "in" ? "analytic_371" : "analytic_707"] ?? (direction === "in" ? "371" : "707") : last;
      showSalePrice();
      if (app.options.items_with_movement) showItem();
    });
    // The account of a warehouse kept by value names it, as in the reference program.
    input("account").addEventListener("change", () => {
      const named = byKind("value").find((w) => (direction === "in" ? w.analytic_371 : w.analytic_707) === input("account").value.trim());
      if (kind() || !named || input("warehouse").value === String(named.id)) return;
      input("warehouse").value = String(named.id);
      input("warehouse").dispatchEvent(new Event("change"));
    });
    input("item_type").addEventListener("change", () => {
      showItem();
      showWarehouses();
      input("name").value = input("code").value = "";
      input("account").value = kind() ? kind()[side.account] ?? "" : last;
    });
    // A purchase offers the prices of the last receipts, a sale those of the article.
    const prices = el("datalist", { id: "last-prices" });
    form.append(prices);
    input("price").setAttribute("list", direction === "in" ? "last-prices" : "offers");
    const listOffers = (offer) => form.querySelector("#offers").replaceChildren(
      ...[...new Set([offer.price, ...offer.others].map((p) => short(p, 2)))].map((p) => el("option", { value: p })));
    const lastPrices = guarded(async () => {
      prices.replaceChildren();
      const v = values(form);
      if (direction !== "in" || !chosenItem()) return;
      const rows = await book("GET", `/last-receipts${query({ item: v.item, ...(v.warehouse && { warehouse: v.warehouse }) })}`);
      prices.replaceChildren(...rows.slice(0, 4).map((r) => el("option", { value: short(r.price, 2) })));
    });
    lastPrices();
    // A line that is changed offers the same prices as when it was typed.
    const article_ = items.find((i) => i.id === line?.item);
    if (direction === "out" && article_ && !article_.in_currency) {
      guarded(async () => {
        const offer = await book("GET", `/items/${article_.id}/offer${query({ partner: current.partner, date: current.date })}`);
        if (chosenItem()?.id !== article_.id || !Number(offer.price)) return;
        // After the price of the last sale only that one passes, which is for a new line.
        if (offer.source !== "ultima vânzare") offered = offer;
        listOffers(offer);
      })();
    }
    input("item").addEventListener("change", guarded(async () => {
      lastPrices();
      const chosen = chosenItem();
      if (!chosen) return;
      input("name").value = chosen.name;
      input("code").value = chosen.code;
      input("unit").value = chosen.unit;
      input("rate").value = exempt ? "0" : short(chosen.vat);
      input("account").value = kind()[side.account] ?? "";
      // The list price shows at once; a customer's own price replaces it when it arrives.
      // A price in currency shows only when it is made into lei.
      offered = null;
      foreign = null;
      const inCurrency = direction === "out" && chosen.in_currency;
      rate.hidden = !inCurrency;
      rate.querySelector("input").value = "";
      if (inCurrency) input("price").value = "";
      else if (direction === "out" && Number(chosen.price)) input("price").value = short(chosen.price, 2);
      if (direction === "out") {
        const shown = input("price").value;
        const offer = await book("GET", `/items/${chosen.id}/offer${query({ partner: current.partner, date: current.date })}`);
        if (chosenItem()?.id === chosen.id && Number(offer.price)) {
          // The price of the last sale is in lei already.
          const converts = inCurrency && offer.source !== "ultima vânzare";
          const at = converts ? await referenceRate(chosen) : null;
          const lei = (p) => (at ? (Number(p) * Number(at)).toFixed(4) : p);
          if (converts) {
            foreign = Number(offer.price);
            if (at) rate.querySelector("input").value = short(at, 4);
            else say("Prețul articolului este în valută. Completați cursul.");
          }
          if (!converts || at) {
            offered = { ...offer, price: lei(offer.price), others: offer.others.map(lei) };
            // What the user has typed meanwhile stays.
            if (input("price").value === shown) input("price").value = short(offered.price, 2);
            listOffers(offered);
          }
        }
      }
      typedOver = {};
      await preview();
    }));
    // The stock of the article in the other warehouses, while the line is typed.
    const elsewhere = el("p", { class: "note wide" });
    // What the sale can take, receipt by receipt, as the reference program shows it beside the line.
    const receipts_ = el("div", { class: "wide" });
    form.append(elsewhere, receipts_);
    const hint = guarded(async () => {
      const article = chosenItem();
      const place = Number(values(form).warehouse);
      const shop = warehouses.find((w) => w.id === place)?.at_sale_price;
      elsewhere.textContent = "";
      receipts_.replaceChildren();
      if (direction === "out" && article && place && !kind()?.unstocked) {
        const rows = await book("GET", `/goods/available${query({ item: article.id, warehouse: place })}`).catch(() => []);
        const gross = Number(article.price_with_vat ?? 0);
        if (rows.length && chosenItem()?.id === article.id) {
          receipts_.replaceChildren(el("h2", {}, `Intrări ${article.name}`), plainTable(["Data", "Nr. doc.", "Preț intrare", "Cant. rămasă", "Total", "P.V. fără TVA", "P.V. cu TVA"],
            rows.map((r) => [roDate(r.date), r.number, money(short(r.price, 2)), short(r.quantity, 3), money((Number(r.quantity) * Number(r.price)).toFixed(2)),
              money(short(article.price ?? "0", 2)), money(gross.toFixed(2))])));
        }
        return;
      }
      if (direction !== "in" || !article || !shop) return;
      const held = (await book("GET", "/stock/current")).filter((s) => s.item === article.id && s.warehouse !== place);
      elsewhere.textContent = held.length ? `Stoc în alte gestiuni: ${held.map((s) => `${nameOf(warehouses, s.warehouse)}: ${short(s.quantity)}`).join(", ")}` : "";
    });
    for (const name of ["item", "warehouse"]) input(name).addEventListener("change", hint);
    hint();
    form.append(el("div", { class: "bar" }, save(async () => {
      const v = values(form);
      v.quantity = evaluate(v.quantity);
      let price = v.price || "0";
      const article = v.item_type ? chosenItem() : null;
      // As in the reference program, an article is not sold for nothing by forgetting its price.
      if (direction === "out" && article && !decimalNumber(price) && !typedOver.value && !typedOver.total) return say("Nu ați completat prețul de vânzare", true);
      // Any of the proposed prices passes; another one raises a question. After the price of
      // the last sale only that one passes, as in the reference program.
      const last_ = offered?.source === "ultima vânzare";
      // The price of an article in currency cannot be compared before a rate made it into lei.
      const usual = offered ? [offered.price, ...(last_ ? [] : offered.others)] : [article?.in_currency ? null : article?.price];
      if (direction === "out" && article && Number(usual[0]) && !usual.some((p) => decimalNumber(price) === Number(p))) {
        const replace = await ask(last_
          ? `Prețul fără TVA de la ultima ieșire a clientului (${short(usual[0], 2)}) diferă de cel introdus. Îl înlocuiți?`
          : `Prețul introdus (${price}) diferă de prețul din Articole (${short(usual[0], 2)}). Îl înlocuiți cu cel din Articole?`, last_);
        if (replace) { price = usual[0]; typedOver = {}; }
      }
      if (typedOver.keep_total) await lineAmounts();
      // An account that the chart lacks can be added under its parent, as the reference program offers.
      if (v.account && !app.accounts.some((a) => a.symbol === v.account)) {
        const stem = v.account.includes(".") ? v.account.replace(/\.[^.]*$/, "") : v.account.slice(0, 3);
        const parent = app.accounts.find((a) => a.symbol === stem);
        if (parent && (await ask(`Contul ${v.account} nu există în planul de conturi. Îl adăugăm?`, true))) {
          await book("POST", "/accounts", { symbol: v.account, name: parent.name, function: parent.function, blocked: false, closing_account: null });
          await refresh();
        }
      }
      const saved = await book(line ? "PUT" : "POST", `/documents/${current.id}/lines${line ? `/${line.id}` : ""}`, {
        item_type: v.item_type || null,
        warehouse: idOrNull(v.warehouse),
        sale_price: salePrice.hidden || !v.sale_price ? null : v.sale_price,
        item: v.item_type ? idOrNull(v.item) : null,
        name: v.name, unit: v.unit, rate: v.rate || null, quantity: v.quantity, price,
        value: typedOver.value ?? null, vat: typedOver.vat ?? null, total: typedOver.total ?? null,
        deductibility: v.deductibility ?? "", account: v.account || null, notes: v.notes,
      });
      if (direction === "in") app.purchaseAccount = v.account;
      // A new line that brings in an article followed by lot asks for its lot. One that takes
      // pieces out is asked when the document is validated.
      if (!line && direction === "in" && Number(v.quantity.replace(",", ".")) > 0 && v.item_type && followed.has(idOrNull(v.item))) app.lotFor = saved.id;
      await reload();
      say(["Linia a fost salvată", article ? await aboutArticle(article) : ""].filter(Boolean).join("\n"));
    }), cancel()));
    noteOnChoice(input("item"), stockNote);
    holder.replaceChildren(form);
    input(line ? "name" : "item_type").focus();
  };

  const showDetail = async () => {
    const data = current ? await book("GET", `/documents/${current.id}`) : { lines: [], payments: [] };
    const [{ activities: chosen, allocations }, goods] = current
      ? await Promise.all([book("GET", `/documents/${current.id}/extras`), book("GET", `/documents/${current.id}/goods`)])
      : [{ activities: {}, allocations: {} }, { choices: {}, projects: {} }];
    const lots = data.lines.some((l) => goods.choices[l.id]);
    // What a piece bought into a warehouse of quantities or kept at sale price sells for, and
    // its markup.
    const sold = (l) => {
      const place = direction === "in" && warehouses.find((w) => w.id === l.warehouse);
      return place && (place.at_sale_price || place.kind === "quantity") ? place : null;
    };
    const retail = (l) => {
      const place = sold(l);
      if (!place) return null;
      const price = Number(l.sale_price) || Number(items.find((i) => i.id === l.item)?.price_with_vat) || 0;
      const quantity = Number(l.quantity);
      if (!price || !quantity) return null;
      const cost = Number(l.value) / quantity;
      const markup = price / (1 + Number(place.vat ?? l.rate) / 100) - cost;
      return { price, markup, percent: cost ? (markup * 100) / cost : 0 };
    };
    const shop = data.lines.some(sold);
    const retailColumn = (title, key) => ({ title, num: true, show: (l) => (retail(l) ? money(retail(l)[key].toFixed(2)) : "") });
    let line = selectedLine = null;
    const locked = !current || current.validated;
    const onLine = (work) => () => (line ? work(line) : say("Selectați o linie", true));
    // The columns in the order of the reference program.
    const lines = grid([{ title: "Tip", show: (l) => itemTypes.find((t) => t.code === l.item_type)?.name ?? "Nedefinit" }, { title: "Gestiune", show: (l) => nameOf(warehouses, l.warehouse) },
      { title: "Denumire", show: (l) => l.name, tip: (l) => stockNote(l.item) }, text("Cod", "code"),
      ...(lots ? [{ title: direction === "in" ? "Lot" : "Lot / intrare", show: (l) => chosenText(goods.choices[l.id]) }] : []), text("UM", "unit"), percent("TVA %", "rate"),
      decimal("Cantitate", "quantity", 3), decimal("Preț unitar", "price", 2), amount("Valoare", (l) => l.value),
      ...ifAny(Object.keys(allocations), () => amount("Repartizat", (l) => allocations[l.id] ?? "0.00")),
      amount("Total", (l) => l.total), amount("TVA", (l) => l.vat), ...(direction === "in" ? [text("Nedeductibil", "deductibility")] : []),
      text("Cont", "account"), ...(direction === "out" ? [amount("Adaos", (l) => l.markup ?? "0.00")] : []),
      // After the account, as for a purchase into a warehouse of goods for sale.
      ...(shop ? [retailColumn("Preț vânzare", "price"), retailColumn("Adaos unitar", "markup"), retailColumn("Adaos %", "percent")] : []),
      text("Informații suplimentare", "notes"),
      ...ifAny(activities, () => ({ title: "Activitate", show: (l) => nameOf(activities, chosen[l.id]) })),
      ...ifAny(projects, () => ({ title: "Proiect", show: (l) => nameOf(projects, goods.projects[l.id]) }))], data.lines, { onselect: (l) => { line = selectedLine = l; } });
    const setActivity = onLine((l) => {
      const form = el("form", { class: "form" }, lookup("Activitate", "activity", activities, chosen[l.id]));
      form.append(el("div", { class: "bar" }, save(async () => {
        await book("PUT", `/documents/${current.id}/lines/${l.id}/activity`, { activity: idOrNull(values(form).activity) });
        await reload();
      }), cancel()));
      holder.replaceChildren(form);
    });
    // The next scan finds the box ready.
    const afterScan = async () => {
      await reload();
      detail.querySelector('[name="barcode"]')?.focus();
    };
    const scanned = {
      add: async (article) => {
        const type = itemTypes.find((t) => t.code === article.item_type);
        const place = type.unstocked ? null : byKind("quantity")[0]?.id ?? null;
        const price = direction === "out" ? article.price ?? "0" : "0";
        await book("POST", `/documents/${current.id}/lines`, { item_type: article.item_type, warehouse: place, item: article.id, quantity: "1", price });
        await afterScan();
      },
      again: async (l) => {
        const { item_type, warehouse, item, name, unit, rate, price, deductibility, account, notes, sale_price } = l;
        await book("PUT", `/documents/${current.id}/lines/${l.id}`,
          { item_type, warehouse, item, name, unit, rate, price, deductibility, account, notes, sale_price, quantity: (Number(l.quantity) + 1).toFixed(3) });
        await afterScan();
      },
    };
    const lotOf = async (l) => {
      const incoming = (direction === "in") === Number(l.quantity) > 0;
      if (!(await chooseLot({ id: current.id, line: l.id, item: l.item, name: l.name, incoming, chosen: goods.choices[l.id] }))) return;
      await reload();
      say("Alegerea a fost salvată");
    };
    const asked = data.lines.find((l) => l.id === app.lotFor);
    app.lotFor = null;
    detail.replaceChildren(...[
      el("div", { class: "bar" },
        button("Adaug _linie", () => editLine(null, data.lines), { disabled: locked }),
        button("Modific linia", onLine((l) => editLine(l, data.lines)), { disabled: locked }),
        button("Șterg linia", onLine(async (l) => {
          if (!(await ask(`Ștergeți linia ${l.name}?`))) return;
          await book("DELETE", `/documents/${current.id}/lines/${l.id}`);
          await reload();
        }), { disabled: locked }),
        ...(activities.length ? [button("Activitate", setActivity)] : []),
        ...(choosesStock() ? [button("Lot", onLine((l) => (l.item ? lotOf(l) : say("Selectați o linie cu articol", true))), { disabled: locked })] : []),
        ...(projects.length ? [button("Proiect", onLine((l) => chooseProject(holder, { path: `/documents/${current.id}/lines/${l.id}/project`, projects, chosen: goods.projects[l.id], name: l.name, done: reload })))] : []),
        ...(locked ? [] : [barcodeField(items, data.lines, lines, itemTypes, scanned)])),
      lines,
    ]);
    if (asked) guarded(() => lotOf(asked))();
    showPaid = () => paid.replaceChildren(el("h2", {}, `${direction === "in" ? "Plăți" : "Încasări"}${current ? ` ${current.number}/${roDate(current.date)}` : ""}`), paymentGrid(data.payments),
      el("p", { class: "sum" }, money(((data.payments.reduce((all, p) => all + cents(p.amount), 0)) / 100).toFixed(2))));
    if (state.details) showPaid(); else paid.replaceChildren();
  };

  const selected = (work) => () => (current ? work(current) : say("Selectați un document", true));
  const validate = async (ids) => {
    if (!ids.length) return say("Selectați un document", true);
    for (const id of ids) if (!(await chooseBefore(id))) return undefined;
    const report = await book("POST", "/documents/validation", { ids });
    await reload();
    say(report.warnings.length ? report.warnings.join("\n") : "Validat");
    for (const id of ids) await offerDeferrals(id);
  };
  const devalidate = (d) => book("POST", `/documents/${d.id}/devalidation`, { delete_payments: false },
    async (question, body) => (!/plăți sau încasări/.test(question) ? body : { delete_payments: (await ask(`Ștergeți și ${side.payments} înregistrate?`)) === true }));
  const buttons = {
    add: button("_Adaug", () => editHeader(null)),
    change: button("_Modific", selected(editHeader)),
    remove: button("_Șterg", selected(async (d) => {
      if (!(await ask(`Ștergeți documentul ${d.number} ${d.partner_name}?`))) return;
      await book("DELETE", `/documents/${d.id}`);
      await reload();
    })),
    validate: button("_Validez", () => validate(ticked.size ? [...ticked] : current ? [current.id] : [])),
    validateShown: button("Validez toate filtrate", () => {
      const ids = rows.filter((d) => !d.validated).map((d) => d.id);
      return ids.length ? validate(ids) : say("Nu există documente nevalidate în listă", true);
    }),
    undoShown: button("Devalidez toate filtrate", async () => {
      const ids = rows.filter((d) => d.validated).map((d) => d.id);
      if (!ids.length) return say("Nu există documente validate în listă", true);
      if (!(await ask(`Devalidați ${ids.length} documente?`))) return;
      // One by one, so that each with money is asked about, as in the reference program; the invoices go before
      // the delivery notes that they took lines from.
      const chosen = rows.filter((d) => d.validated).sort((a, b) => (a.type === "A") - (b.type === "A"));
      try {
        for (const d of chosen) await devalidate(d);
      } finally {
        await reload();
      }
      say("Devalidat");
    }),
    undo: button("_Devalidez", selected(async (d) => {
      await devalidate(d);
      await reload();
    })),
    pay: button(side.pay, selected(async (d) => {
      const start = await book("GET", `/documents/${d.id}/payment`);
      const form = el("form", { class: "form" },
        field("Cont", "account", start.account, { list: "account-list" }), field("Suma", "amount", start.amount, { inputmode: "decimal" }),
        field("Nr. document", "number", start.number), field("Data", "date", start.date, { type: "date" }));
      // An account in currency pays at a rate; the difference of the lei is booked.
      const foreign = [field("Monedă", "currency", "EUR"), field("Curs", "rate", "", { inputmode: "decimal", placeholder: "BNR" }),
        field("Suma stinsă (lei)", "settled", "", { inputmode: "decimal", placeholder: "cât acoperă suma" })];
      const inCurrency = () => /^(5314|5124)/.test(form.querySelector("[name=account]").value.trim());
      const showForeign = () => {
        for (const node of foreign) node.hidden = !inCurrency();
        form.querySelector("[name=amount]").parentElement.firstChild.textContent = inCurrency() ? "Suma (valută)" : "Suma";
      };
      form.append(...foreign);
      form.querySelector("[name=account]").addEventListener("input", showForeign);
      showForeign();
      form.append(el("div", { class: "bar" }, save(async () => {
        const v = values(form);
        if (inCurrency()) {
          await book("POST", `/documents/${d.id}/currency-payment`, {
            date: v.date, account: v.account, amount: typed(v.amount), currency: v.currency, rate: v.rate ? v.rate.replace(",", ".") : null,
            settled: v.settled ? typed(v.settled) : null, number: v.number,
          });
        } else await book("POST", `/documents/${d.id}/payment`, { date: v.date, account: v.account, number: v.number, amount: typed(v.amount) });
        await reload();
        say("Înregistrat");
      }), cancel()));
      holder.replaceChildren(form);
      form.querySelector("[name=amount]").select();
    })),
    storno: button("Stor_nez", selected(async (d) => {
      const copy = await book("POST", `/documents/${d.id}/storno`, {});
      await showSaved(copy, `S-a creat documentul ${copy.number}, nevalidat`);
    })),
    note: button("N._C.", selected(async (d) => {
      const entries = await book("GET", `/documents/${d.id}/entries`);
      holder.replaceChildren(el("h2", {}, "Nota contabilă"), entryGrid(withHeaders(entries)));
    })),
    etransport: button("e-Transport", selected(async (d) => {
      app.transportId = (await book("POST", `/transports/from-document/${d.id}`, {})).id;
      await open("etransport");
    })),
    settle: button("Reglare stornare", selected((d) => stornoPanel(holder, d, reload))),
  };
  // What belongs to the lines stands over them; what prints, with the operations.
  const toolBar = el("div", { class: "bar links" });
  const prints = el("span", { class: "prints" });
  const toolNote = el("div");
  const shop = el("div", { class: "shop-orders" });
  const showTools = async () => {
    const tools = await documentTools({
      get current() { return current; }, direction, rows, holder, reload, warehouses, line: () => selectedLine,
    });
    const printing = tools.buttons.filter((b) => /^(Tipărire|Garanție)/.test(b.textContent));
    prints.replaceChildren(...printing);
    toolBar.replaceChildren(...tools.buttons.filter((b) => !printing.includes(b)));
    toolNote.replaceChildren(tools.note);
  };
  const update = () => {
    const validated = Boolean(current?.validated);
    buttons.change.disabled = validated && direction === "in";
    buttons.remove.disabled = validated;
    for (const name of ["undo", "storno", "note"]) buttons[name].disabled = !validated;
    buttons.pay.disabled = !(validated && cents(current.unpaid) !== 0);
    buttons.settle.hidden = !(current && cents(current.total) < 0);
    buttons.settle.disabled = !(current && (!validated || cents(current.unpaid) < 0));
  };

  const tick = {
    title: "✓", class: "more", sort: (d) => (ticked.has(d.id) ? 0 : 1),
    show: (d) => el("input", { type: "checkbox", "aria-label": `Alege ${d.number}`, checked: ticked.has(d.id), onchange: (e) => (e.target.checked ? ticked.add(d.id) : ticked.delete(d.id)) }),
  };
  const table = grid([tick, lockColumn, { ...text("Tip", "type"), hint: "gol = factură, A = aviz, B = bon de casă" }, ...(direction === "in" ? [text("Nr. int.", "internal")] : []), text("Nr. doc.", "number"),
    text("Cod", "partner_code"), { title: side.partner, show: (d) => d.partner_name, tip: (d) => partnerNote(d.partner) }, flag("TVA I", "cash_vat"), date("Data", "date"), date("Scadent", "due"),
    ...(direction === "out" && rows.some((d) => d.type === "B") ? [{ title: "Nr. bonuri", num: true, show: (d) => (d.type === "B" ? marks[d.id]?.receipts || 1 : 0) }] : []),
    amount("Valoare", (d) => d.value), ...(shared ? [amount("Repartizat", (d) => distributed.get(String(d.id)) ?? "0.00")] : []),
    amount("TVA", (d) => d.vat), amount("Total", (d) => d.total), amount("Neachitat", (d) => d.unpaid),
    ...(direction === "out" ? [amount("Adaos", (d) => d.markup ?? "0.00"), { title: "Curs ref.", num: true, show: (d) => (marks[d.id]?.ref_rate ? short(marks[d.id].ref_rate, 4) : "") }]
      : [text("ID încărcare SPV", "spv_id")]),
    { ...flag("Validat", "validated"), class: "more" },
    // The further header columns show with ">>".
    ...[...(direction === "out" ? [text("ID SPV", "spv_id")] : []),
      { title: "Data document", show: (d) => (d.document_date ? roDate(d.document_date) : "") },
      text("Informații suplimentare", "notes"), ...ifAny(agents, () => nameColumn("Agent", "agent", agents))].map((column) => ({ ...column, class: "more" }))], rows, {
    rowClass: (d) => {
      if (direction !== "out") return "";
      if (marks[d.id]?.mailed) return "mailed";
      if (d.spv_id) return "sent";
      return app.options.cash_register && (d.type === "B" || d.type === "C") && !marks[d.id]?.receipt_made ? "unprinted" : "";
    },
    selected: (d) => d.id === current?.id,
    onselect: guarded(async (d) => {
      if (current?.id === d.id) return;
      current = d;
      state.id = d.id;
      holder.replaceChildren();
      update();
      await showDetail();
      await showTools();
    }),
  });

  update();
  await showDetail();
  await showTools();
  show(root, side.long,
    period((v) => { state.partner = v.partner; state.validated = v.validated; return reload(); },
      choice(side.partner, "partner", [["", "Toți"], ...partners.map((p) => [String(p.id), `${p.code} ${p.name}`, p])], state.partner ?? ""),
      choice("Stare", "validated", [["", "Toate"], ["true", "Validate"], ["false", "Nevalidate"]], state.validated ?? "")),
    el("div", { class: "bar" }, ...["add", "change", "remove", "validate", "pay", "storno", "settle", "note"].map((name) => buttons[name]), prints, buttons.undo, detailsButton(paid, state, () => showPaid()), quickSearch(() => table)),
    el("div", { class: "bar" }, buttons.validateShown, buttons.undoShown, buttons.etransport,
      direction === "out" && !restricted() ? button("Import din magazine online", () => shopOrders(shop, reload)) : null),
    shop, holder, sided(table, paid, state), toolNote, toolBar, detail);
}

export const paymentGrid = (payments) => grid([text("Tip", "register"), date("Data", "date"), text("Număr", "number"),
  { title: "Suma", num: true, show: (p) => money(p.amount) }, { title: "Cont", show: (p) => p.account ?? (p.number ? "stornare" : "corectare") },
  text("Explicație", "explanation"), amount("TVA la încasare / plată", (p) => p.vat)], payments);

export const trade = {
  purchases: (root) => documents(root, "in"),
  sales: (root) => documents(root, "out"),
};
