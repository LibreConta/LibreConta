// Foreign currency: purchases and sales, cash and bank in currency, exchange rates and the
// month-end revaluation.
import { documentFilter, narrowed, noCashVat } from "./documents.js";
import { fileField } from "./file-field.js";
import { lockColumn } from "./icons.js";
import { chooseBefore } from "./lots.js";
import { cashButtons } from "./sales-tools.js";
import { dayButtons } from "./treasury.js";
import { currencyRegisterSheet } from "./sales-print.js";
import { noteOnChoice, partnerNotes, restricted, stockNotes } from "./hover.js";
import { panel, printSheet, raw, small, sum, table, tickBox } from "./panel.js";
import { articleByName, itemSearch, partnerSearch, stornoPanel } from "./sales-tools.js";
import { fetchMissingRates, rateOf, rateSourceBar, supplierWarning } from "./online.js";
import { documentTools, offerDeferrals, quantityKeys, evaluate } from "./trade-tools.js";
import { amount, app, ask, book, button, optionData, cents, check, choice, date, decimal, detailsButton, el, entryGrid, field, flag, grid, guarded, idOrNull, ifAny, iso, lookup, money, monthTitle, newDate, newLine, nameOf, open, period, query, quickSearch, roDate, say, sayNotes, short, show, sided, text, typed, values, withHeaders, leading, must } from "./ui.js";

// Those that BNR publishes a rate for, the usual ones first.
const currencies = "EUR USD GBP CHF HUF AED AUD BRL CAD CNY CZK DKK EGP HKD IDR ILS INR ISK JPY KRW MDL MXN MYR NOK NZD PHP PLN RSD RUB SEK SGD THB TRY UAH ZAR".split(" ");
const shared = [["", "Factură"], ["T", "T - Taxare inversă"], ["A", "A - Aviz de însoțire"], ["N", "N - Nontransfer"], ["E", "E - Excepții art. 278 (4) și (7)"],
  ["U", "U - Servicii art. 311"], ["H", "H - Bunuri second-hand art. 312"], ["n", "n - Neimpozabile"], ["L", "L - Factură emisă de client"]];
const sides = {
  in: { title: "Intrări - valută", partners: "/suppliers", partner: "Furnizor", usable: "purchasable", account: "account", pay: "_Plată",
    types: shared.map(([code, name]) => [code, code === "L" ? "L - Emisă în numele furnizorului" : name]) },
  out: {
    title: "Ieșiri - valută", partners: "/customers", partner: "Client", usable: "sellable", account: "income_account", pay: "Înca_sare",
    types: ["", "T", "A", "N", "E", "S", "d", "U", "H", "W", "X", "Y", "n", "L", "s"].map((code) => shared.find(([c]) => c === code) ?? [code, {
      S: "S - Scutit cu drept de deducere", d: "d - art. 294 (5) c și d", W: "W - Transfer art. 270", X: "X - Regim special art. 314-315",
      Y: "Y - Servicii art. 278 (1)", s: "s - Scutit fără drept de deducere",
    }[code]]),
    // Not offered any more, but a document that has one keeps it.
    kept: [["D", "D - art. 294 (5) a și b"], ["M", "M - Factură simplificată"]],
  },
};
const rateText = (rate) => short(rate, 4);

/** The name of the source of the rates, as the empty boxes of a rate say it. */
const rateName = async () => ((await book("GET", "/rates/source")).source === "ecb" ? "BCE" : "BNR");

async function documents(root, direction) {
  const side = sides[direction];
  const purchase = direction === "in";
  const state = (app.fx ??= { in: {}, out: {} })[direction];
  const [partners, itemTypes, items, warehouses, activities, agents] = await Promise.all(
    [side.partners, "/item-types", "/items", "/warehouses", "/groups/activities", "/agents"].map((path) => book("GET", path)));
  const names = await book("GET", `/line-names${query({ direction })}`);
  const [levels, partnerNote] = await Promise.all([book("GET", "/stock/current").catch(() => []), partnerNotes(side.partners.slice(1))]);
  const stockNote = stockNotes(levels, warehouses);
  const rows = narrowed(await book("GET", `/fx/documents${query({ direction, from: app.from, to: app.to })}`), state, (d) => d.unpaid_fx);
  root.filtering = () => documentFilter(state, { direction, partners, types: side.types });
  const distributed = new Map(purchase && !restricted() ? Object.entries(await book("GET", "/distributed-costs")) : []);
  const shared = rows.some((d) => Number(distributed.get(String(d.id))));
  const markups = purchase ? new Map() : new Map((await book("GET", `/documents${query({ direction, from: app.from, to: app.to })}`)).map((d) => [d.id, d.markup]));
  let current = rows.find((d) => d.id === state.id) ?? rows.at(-1) ?? null;
  let selectedLine = null;
  const holder = el("div", { class: "holder" });
  const detail = el("div");
  const paid = el("aside", { class: "details" });
  let showPaid = () => {};
  const toolBar = el("div", { class: "bar links" });
  const prints = el("span", { class: "prints" });
  const toolNote = el("div");
  const reload = () => open(app.screen);
  const kept = side.kept ?? [];
  const kindName = (kind) => [...side.types, ...kept].find(([code]) => code === kind)?.[1] ?? kind;

  // What an empty rate takes: the source that is chosen with the exchange rates.
  const source = await rateName();
  const published = "Gol: cursul publicat în ultima zi bancară dinaintea datei";
  const editHeader = (doc) => {
    const h = doc ?? { type: "", number: "", partner: null, cash_vat: false, date: newDate(), due: "", currency: "EUR", rate: "", reception_rate: "", notes: "", document_date: null, spv_id: "" };
    const form = panel(holder, null, [
      choice("Tip", "type", [...side.types, ...kept.filter(([code]) => code === h.type)], h.type),
      field("Nr. doc.", "number", h.number, !purchase && !doc ? { placeholder: "automat" } : {}),
      lookup(side.partner, "partner", partners, h.partner),
      check("TVA I", "cash_vat", h.cash_vat),
      field("Data", "date", h.date, { type: "date", required: true }),
      field("Scadent", "due", h.due ?? "", { type: "date" }),
      field("Moneda", "currency", h.currency, { list: "currency-list", required: true }),
      purchase ? field("Curs recepție", "reception_rate", h.reception_rate ? rateText(h.reception_rate) : "", { inputmode: "decimal", placeholder: source, title: published }) : null,
      field(purchase ? "Curs factură" : "Curs", "rate", h.rate ? rateText(h.rate) : "", { inputmode: "decimal", placeholder: purchase ? "ca la recepție" : source, ...(purchase ? {} : { title: published }) }),
      // Two dates are asked: this one says when it is needed.
      el("span", { class: "dated" }, field("Data document", "document_date", h.document_date ?? "", { type: "date", title: "Data = data înregistrării în contabilitate; Data document = data scrisă pe factură" }),
        el("small", { class: "note" }, "numai dacă diferă de data înregistrării")),
      // The four accounts of an import stand together, on a line of their own.
      purchase ? newLine() : null,
      purchase ? field("Cont taxă vamală", "duty_account", doc?.duty_account ?? "", { list: "account-list", placeholder: "446", size: "6" }) : null,
      purchase ? field("Cont comision vamal", "commission_account", doc?.commission_account ?? "", { list: "account-list", placeholder: "446", size: "6" }) : null,
      purchase ? field("Cont accize", "excise_account", doc?.excise_account ?? "", { list: "account-list", placeholder: "446", size: "6" }) : null,
      purchase ? field("Cont corespondent TVA", "vat_account", doc?.vat_account ?? "", { list: "account-list", placeholder: "462", size: "6" }) : null,
      field("Informații suplimentare", "notes", h.notes),
      ...ifAny(agents, () => lookup("Agent", "agent", agents, h.agent)),
    ], async (v) => {
      const body = {
        direction, type: v.type, number: v.number, partner: Number(v.partner), cash_vat: v.cash_vat, date: v.date, due: v.due || null,
        spv_id: h.spv_id, document_date: v.document_date || null, notes: v.notes, agent: idOrNull(v.agent ?? ""), currency: v.currency,
        rate: v.rate ? raw(v.rate) : null, reception_rate: v.reception_rate ? raw(v.reception_rate) : null,
        duty_account: v.duty_account || null, commission_account: v.commission_account || null,
        excise_account: v.excise_account || null, vat_account: v.vat_account || null,
      };
      const saved = await book(doc ? "PUT" : "POST", doc ? `/fx/documents/${doc.id}` : "/fx/documents", body);
      state.id = saved.id;
      await reload();
      // An invoice of an earlier month goes to the regularisations of the VAT return.
      const late = body.document_date && body.document_date.slice(0, 7) < body.date.slice(0, 7) && app.settings.vat !== "none";
      say(`Documentul ${saved.number} a fost salvat${late ? ". Data documentului este dintr-o lună anterioară: factura intră la regularizările decontului 300" : ""}`);
    });
    const input = (name) => form.querySelector(`[name=${name}]`);
    const suggest = guarded(async () => {
      const v = values(form);
      if (!v.currency || !v.date) return;
      const rate = await rateOf(v.currency.toUpperCase(), v.date);
      const target = input(purchase ? "reception_rate" : "rate");
      if (rate && !doc) target.value = rateText(rate.rate);
    });
    for (const name of ["currency", "date"]) input(name).addEventListener("change", suggest);
    form.prepend(partnerSearch(input("partner"), partners, direction));
    noteOnChoice(input("partner"), partnerNote);
    const cashVat = guarded(async () => {
      const v = values(form);
      if (doc) return;
      if (noCashVat.includes(v.type)) input("cash_vat").checked = false;
      else if (v.partner && v.date) {
        input("cash_vat").checked = (await book("GET", `/partner-defaults${query({ partner: v.partner, date: v.date })}`)).cash_vat;
        if (purchase) await supplierWarning(v.partner);
      }
    });
    for (const name of ["partner", "type"]) input(name).addEventListener("change", cashVat);
    if (!doc) suggest();
  };

  const editLine = (line, data) => {
    const doc = data.document;
    const usable = itemTypes.filter((t) => t[side.usable]);
    const untaxed = !purchase && ["T", "E", "N", "S", "D", "d", "W", "n", "s"].includes(doc.type);
    const importing = purchase && doc.zone === "outside" && !["T", "A", "N", "E"].includes(doc.type);
    const l = line ?? { item_type: null, warehouse: null, item: null, name: "", unit: "BUC", rate: untaxed || (!purchase && doc.zone !== "domestic") ? "0.00" : "21.00", quantity: "1.000", deductibility: "", account: "", notes: "",
      fx: { price: "0.0000", value: "0.00", vat: "0.00", transport: "0.00", duty: "0.00", commission: "0.00", excise: "0.00", vat_base: "0.00", tariff: null } };
    const offered = () => warehouses.filter((w) => w.kind === (values(form).item_type ? "quantity" : "value"));
    const typedOver = {};
    const form = panel(holder, null, [
      choice("Tip articol", "item_type", [["", "Nedefinit"], ...usable.map((t) => [t.code, `${t.code} ${t.name}`])], l.item_type ?? ""),
      lookup("Gestiune", "warehouse", warehouses, l.warehouse),
      choice("Articol", "item", [["", ""], ...items.map((i) => [String(i.id), `${i.code} ${i.name}`, i])], String(l.item ?? "")),
      field("Denumire articol/serviciu", "name", l.name, { maxlength: 100, required: true }),
      field("UM", "unit", l.unit, { list: "unit-list" }),
      field("TVA %", "rate", short(l.rate), { inputmode: "decimal" }),
      field("Cantitate", "quantity", short(l.quantity), { inputmode: "decimal", required: true }),
      field(`Preț unitar (${doc.currency})`, "price", short(l.fx.price, 2), { inputmode: "decimal" }),
      field(`Valoare (${doc.currency})`, "value", line ? l.fx.value : "", { inputmode: "decimal", placeholder: "calculată" }),
      untaxed || importing ? null : field(`TVA (${doc.currency})`, "vat", line ? l.fx.vat : "", { inputmode: "decimal", placeholder: "calculată" }),
      purchase ? field("Accize (lei)", "excise", l.fx.excise, { inputmode: "decimal" }) : null,
      importing ? field("Repartizat (lei)", "transport", l.fx.transport, { inputmode: "decimal" }) : null,
      importing ? field("Taxe vamale (lei)", "duty", l.fx.duty, { inputmode: "decimal" }) : null,
      importing ? field("Comision vamă (lei)", "commission", l.fx.commission, { inputmode: "decimal" }) : null,
      importing ? field("Baza TVA (lei)", "vat_base", "", { inputmode: "decimal", placeholder: "calculată" }) : null,
      field("Preț unitar (lei)", "lei_price", "", { inputmode: "decimal", placeholder: line ? short(line.price, 2) : "calculat" }),
      // Typed over the computed lei; they hold while the rates of the document stay.
      field("Valoare (lei)", "lei_value", "", { inputmode: "decimal", placeholder: line ? line.value : "calculată" }),
      untaxed ? null : field("TVA (lei)", "lei_vat", "", { inputmode: "decimal", placeholder: line ? line.vat : "calculată" }),
      importing && data.tariffs.length ? lookup("Poziție tarifară", "tariff", data.tariffs.map((t) => ({ id: t.id, code: t.code, name: "" })), l.fx.tariff) : null,
      purchase ? choice("Nedeductibil", "deductibility", [["", ""], ["I", "Nedeductibil integral"], ["N50", "Nedeductibil 50%"]], l.deductibility) : null,
      field("Cont", "account", l.account, { list: "account-list" }),
      purchase && warehouses.some((w) => w.at_sale_price || w.kind === "value") ? field("Preț vânzare + TVA", "sale_price", l.sale_price ? short(l.sale_price, 2) : "", { inputmode: "decimal", placeholder: "din Articole" }) : null,
      field("Informații suplimentare", "notes", l.notes),
    ], async (v) => {
      const number = (key) => (v[key] ? typed(v[key]) : null);
      const saved = await book(line ? "PUT" : "POST", `/fx/documents/${doc.id}/lines${line ? `/${line.id}` : ""}`, {
        item_type: v.item_type || null, warehouse: idOrNull(v.warehouse), item: v.item_type ? idOrNull(v.item) : null,
        name: v.name, unit: v.unit, rate: v.rate || null, quantity: evaluate(v.quantity), price: raw(v.price),
        value: typedOver.value ? number("value") : null, vat: typedOver.vat ? number("vat") : null,
        deductibility: v.deductibility ?? "", account: v.account || null, notes: v.notes, sale_price: v.sale_price ? raw(v.sale_price) : null,
        excise: number("excise"), transport: number("transport"), duty: number("duty"), commission: number("commission"),
        vat_base: typedOver.vat_base ? number("vat_base") : null, tariff: idOrNull(v.tariff ?? ""),
      });
      if (v.lei_value || v.lei_vat) {
        await book("PUT", `/fx/documents/${doc.id}/lines/${line?.id ?? saved}/lei`, { value: number("lei_value"), vat: number("lei_vat") });
      }
      await reload();
      say("Linia a fost salvată");
    });
    const input = (name) => form.querySelector(`[name=${name}]`);
    // The program finds the account of an article and of a global-value warehouse by itself.
    const needs = () => { input("account").required = !input("item_type").value && warehouses.find((w) => w.id === Number(input("warehouse").value))?.kind !== "value"; };
    form.addEventListener("change", needs);
    needs();
    for (const name of ["value", "vat", "vat_base"]) input(name)?.addEventListener("input", () => { typedOver[name] = true; });
    // A price or a VAT typed in lei gives that of the currency, at the rate of the document.
    const lineRate = Number(purchase ? doc.reception_rate : doc.rate);
    const inCurrency = (name, decimals) => (Number(typed(input(name).value)) / lineRate).toFixed(decimals);
    input("lei_price").addEventListener("input", () => {
      if (!lineRate || !input("lei_price").value.trim()) return;
      input("price").value = short(inCurrency("lei_price", 4), 2);
      input("price").dispatchEvent(new Event("input", { bubbles: true }));
      // The lei value is that of the typed price, not of the rounded currency one.
      const quantity = Number(evaluate(input("quantity").value).replace(",", "."));
      if (quantity) input("lei_value").value = (quantity * Number(typed(input("lei_price").value))).toFixed(2);
    });
    // A typed lei value gives that of the currency, from which the price and the VAT follow.
    input("lei_value").addEventListener("input", () => {
      if (!lineRate || !input("lei_value").value.trim()) return;
      input("value").value = inCurrency("lei_value", 2);
      typedOver.value = true;
    });
    input("lei_vat")?.addEventListener("input", () => {
      if (!lineRate || !input("vat") || !input("lei_vat").value.trim()) return;
      input("vat").value = inCurrency("lei_vat", 2);
      typedOver.vat = true;
    });
    if (input("sale_price")) {
      const number = (name) => Number(raw(input(name).value).replace(",", "."));
      const markup = field("Adaos %", "markup", "", { inputmode: "decimal" });
      const unitMarkup = field("Adaos unitar", "unit_markup", "", { readonly: true });
      input("sale_price").parentElement.after(unitMarkup, markup);
      const amountOf = (name) => (input(name)?.value.trim() ? Number(typed(input(name).value)) : 0);
      // What a piece costs in lei, with its part of the transport and the customs charges.
      const cost = () => {
        const quantity = Number(evaluate(input("quantity").value).replace(",", "."));
        const goods = input("lei_value").value.trim() || !quantity ? null : number("price") * Number(doc.reception_rate);
        const charges = amountOf("transport") + amountOf("duty") + amountOf("commission") + amountOf("excise");
        return (goods ?? amountOf("lei_value") / (quantity || 1)) + (quantity ? charges / quantity : 0);
      };
      const factor = () => cost() * (1 + number("rate") / 100);
      const shown = () => {
        const sale = number("sale_price") / (1 + number("rate") / 100);
        markup.querySelector("input").value = number("sale_price") && factor() ? ((number("sale_price") / factor() - 1) * 100).toFixed(2) : "";
        unitMarkup.querySelector("input").value = number("sale_price") ? (sale - cost()).toFixed(2) : "";
      };
      markup.addEventListener("input", () => {
        input("sale_price").value = short((factor() * (1 + Number(raw(markup.querySelector("input").value).replace(",", ".")) / 100)).toFixed(2), 2);
        unitMarkup.querySelector("input").value = (number("sale_price") / (1 + number("rate") / 100) - cost()).toFixed(2);
      });
      for (const name of ["sale_price", "price", "quantity", "transport", "duty", "commission", "excise", "lei_value"]) input(name)?.addEventListener("input", shown);
      shown();
    }
    quantityKeys(input("quantity"), () => {});
    const showItem = () => {
      const type = usable.find((t) => t.code === input("item_type").value);
      input("item").parentElement.hidden = !type;
      input("item").replaceChildren(el("option", { value: "" }, ""), ...items.filter((i) => i.item_type === type?.code).map((i) => el("option", { value: i.id, selected: i.id === l.item, ...optionData(i) }, `${i.code} ${i.name}`)));
      const select = input("warehouse");
      const value = select.value;
      select.replaceChildren(el("option", { value: "" }, ""), ...offered().map((w) => el("option", { value: w.id }, `${w.code} ${w.name}`)));
      select.value = value;
      input("name").readOnly = Boolean(type);
    };
    input("item_type").addEventListener("change", () => {
      showItem();
      input("account").value = usable.find((t) => t.code === input("item_type").value)?.[side.account] ?? "";
    });
    input("item").addEventListener("change", () => {
      const chosen = items.find((i) => i.id === Number(input("item").value));
      if (!chosen) return;
      input("name").value = chosen.name;
      input("unit").value = chosen.unit;
      // The price of an item priced in currency is in the currency of the invoice already.
      if (!purchase && chosen.in_currency && doc.currency === "EUR" && Number(chosen.price)) input("price").value = short(chosen.price, 2);
    });
    showItem();
    noteOnChoice(input("item"), stockNote);
    const choose = (article) => {
      input("item_type").value = article.item_type;
      input("item_type").dispatchEvent(new Event("change"));
      input("item").value = String(article.id);
      input("item").dispatchEvent(new Event("change"));
      input("quantity").select();
    };
    form.prepend(itemSearch(items, usable, side.usable, choose, input("item")));
    input("name").setAttribute("list", "line-names");
    form.append(el("datalist", { id: "line-names" }, ...names.map((n) => el("option", { value: n }))));
    articleByName(form, items, usable, choose);
  };

  const tariffs = (data) => {
    // "Modific" takes a position into the fields; saving then changes that one.
    let changed = null;
    const take = (t) => {
      changed = t.id;
      for (const key of ["code", "transport", "duty", "commission", "excise", "vat"]) form.querySelector(`[name=${key}]`).value = t[key];
      form.querySelector("[name=code]").focus();
    };
    const rowsOf = data.tariffs.map((t) => [t.code, money(t.transport), money(t.duty), money(t.commission), money(t.excise), money(t.vat),
      el("span", {}, button("Modific", () => take(t)),
        button("Șterg", async () => { await book("DELETE", `/fx/documents/${current.id}/tariffs/${t.id}`); await reload(); }))]);
    const form = panel(holder, "Poziții tarifare", [
      el("div", { class: "wide" }, table(["Poziție", "Repartizat (RON)", "Taxă vamă", "Comision", "Accize", "TVA", ""], rowsOf)),
      field("Poziție", "code"), field("Repartizat (RON)", "transport", "0"), field("Taxă vamă", "duty", "0"), field("Comision", "commission", "0"), field("Accize", "excise", "0"), field("TVA din declarație", "vat", "0"),
    ], async (v) => {
      await book(changed ? "PUT" : "POST", `/fx/documents/${current.id}/tariffs${changed ? `/${changed}` : ""}`,
        { code: v.code, transport: typed(v.transport), duty: typed(v.duty), commission: typed(v.commission), excise: typed(v.excise), vat: typed(v.vat) });
      await reload();
    });
  };

  const payment = async (doc) => {
    const start = await book("GET", `/fx/documents/${doc.id}/payment`);
    const preview = el("p", { class: "note wide" });
    const form = panel(holder, `${purchase ? "Plăți" : "Încasări"} - ${doc.currency}`, [
      field("Data", "date", start.date, { type: "date" }),
      field("Cont", "account", start.account, { list: "account-list" }),
      field("Monedă cont", "currency", start.currency, { list: "currency-list" }),
      field("Suma", "amount", start.amount, { inputmode: "decimal" }),
      field(`Suma stinsă (${doc.currency})`, "settled", "", { inputmode: "decimal", placeholder: "egală cu suma" }),
      field("Nr. document", "number", start.number),
      field(purchase ? "Curs plată" : "Curs încasare", "rate", rateText(start.rate), { inputmode: "decimal" }),
      field("Cont diferențe", "difference_account", "", { list: "account-list", placeholder: "6651 / 7651" }),
      check("Cu înregistrarea diferențelor de curs valutar", "differences", true),
      preview,
    ], async (v) => {
      await book("POST", `/fx/documents/${doc.id}/payment`, {
        date: v.date, account: v.account, amount: typed(v.amount), currency: v.currency || null, rate: raw(v.rate),
        settled: v.settled ? typed(v.settled) : null, number: v.number, differences: v.differences,
        difference_account: v.difference_account || null,
      });
      await reload();
      say("Înregistrat");
    });
    const difference = () => {
      const v = values(form);
      const lei = v.account.startsWith("5314") || v.account.startsWith("5124") ? Number(typed(v.amount)) * Number(raw(v.rate).replace(",", ".")) : Number(typed(v.amount));
      const settled = Number(typed(v.settled || v.amount));
      const gap = Math.round((lei - settled * Number(start.rate)) * 100) / 100;
      const loss = purchase ? gap > 0 : gap < 0;
      preview.textContent = gap ? `Diferențe curs: ${money(Math.abs(gap).toFixed(2))} (${loss ? "cheltuială" : "venit"})` : "Diferențe curs: 0.00";
    };
    form.addEventListener("input", difference);
    difference();
  };

  // Without a document the table of lines stands empty, as in the reference program.
  const none = { document: { currency: "EUR", validated: true }, lines: [], fx_payments: [], tariffs: [] };
  const showDetail = async () => {
    const data = current ? await book("GET", `/fx/documents/${current.id}`) : none;
    const { activities: chosen, allocations } = current ? await book("GET", `/documents/${current.id}/extras`) : { activities: {}, allocations: {} };
    const lineMarkups = purchase || !current ? new Map() : new Map((await book("GET", `/documents/${current.id}`)).lines.map((l) => [l.id, l.markup]));
    let line = selectedLine = null;
    const doc = data.document;
    const locked = doc.validated;
    const onLine = (work) => () => (line ? work(line) : say("Selectați o linie", true));
    const outside = purchase && doc.zone === "outside";
    // The columns in the order of the reference program: a sale names the VAT rate after the unit.
    const rateColumn = { title: "%", num: true, show: (l) => short(l.rate) };
    const lines = grid([{ title: "Tip", show: (l) => itemTypes.find((t) => t.code === l.item_type)?.name ?? "" }, { title: "Gestiune", show: (l) => nameOf(warehouses, l.warehouse) },
      { title: "Denumire", show: (l) => l.name, tip: (l) => stockNote(l.item) }, text("Cod", "code"), text("UM", "unit"), ...(purchase ? [] : [rateColumn]), decimal("Cantitate", "quantity", 3),
      { title: `Preț unitar (${doc.currency})`, num: true, show: (l) => money(short(l.fx.price, 2)) },
      // No key on the lei price: the field named "price" is that of the currency.
      amount(`Valoare (${doc.currency})`, (l) => l.fx.value), { title: "Preț unitar (lei)", num: true, show: (l) => money(short(l.price, 2)), sort: (l) => Number(l.price) }, amount("Valoare (lei)", (l) => l.value),
      amount("Accize", (l) => l.fx.excise),
      ...ifAny(Object.keys(allocations), () => amount(outside ? "Repartizat (facturi)" : "Repartizat (lei)", (l) => allocations[l.id] ?? "0.00")),
      ...(outside ? [amount("Repartizat", (l) => l.fx.transport), amount("Taxe vamale", (l) => l.fx.duty), amount("Comision vamă", (l) => l.fx.commission), amount("Baza TVA", (l) => l.fx.vat_base)] : []),
      ...(purchase ? [rateColumn] : [amount(`TVA (${doc.currency})`, (l) => l.fx.vat)]), amount("TVA", (l) => l.vat), ...(purchase ? [text("Nedeductibil", "deductibility")] : []),
      amount("Total", (l) => sum([l.total, l.fx.duty, l.fx.commission, l.fx.excise, l.fx.transport, allocations[l.id] ?? "0.00"], (v) => v)), text("Cont", "account"), ...(purchase ? [] : [amount("Adaos", (l) => lineMarkups.get(l.id) ?? "0.00")]), text("Informații suplimentare", "notes"),
      ...ifAny(activities, () => ({ title: "Activitate", show: (l) => nameOf(activities, chosen[l.id]) }))],
    data.lines, { onselect: (l) => { line = selectedLine = l; } });
    const setActivity = onLine((l) => panel(holder, `Activitate ${l.name}`, [lookup("Activitate", "activity", activities, chosen[l.id])], async (v) => {
      await book("PUT", `/documents/${doc.id}/lines/${l.id}/activity`, { activity: idOrNull(v.activity) });
      await reload();
    }));
    detail.replaceChildren(...[
      el("h2", {}, "Liniile documentului"),
      el("div", { class: "bar" },
        button("Adaug _linie", () => editLine(null, data), { disabled: locked }),
        button("Modific linia", onLine((l) => editLine(l, data)), { disabled: locked }),
        button("Șterg linia", onLine(async (l) => {
          if (!await ask(`Ștergeți linia ${l.name}?`)) return;
          await book("DELETE", `/documents/${doc.id}/lines/${l.id}`);
          await reload();
        }), { disabled: locked }),
        ...(activities.length ? [button("Activitate", setActivity)] : []),
        ...(outside ? [button("Poziții tarifare", () => tariffs(data), { disabled: locked })] : [])),
      lines,
    ]);
    showPaid = () => paid.replaceChildren(...(current ? [
      el("h2", {}, `${doc.number}/${roDate(doc.date)}`),
      el("p", { class: "note" }, `Curs ${rateText(purchase ? doc.reception_rate : doc.rate)} | Valoare ${money(doc.value_fx)} ${doc.currency} | TVA ${money(doc.vat_fx)} ${doc.currency} | Total ${money(doc.total_fx)} ${doc.currency} | Neachitat ${money(doc.unpaid_fx)} ${doc.currency}`),
      // The header sums of the lines, in lei.
      el("p", { class: "note" }, `Lei: valoare ${money(doc.value)} | TVA ${money(doc.vat)} | total ${money(doc.total)}${purchase ? ` | accize ${money(sum(data.lines, (l) => l.fx.excise))}` : ""}${outside ? ` | repartizat ${money(sum(data.lines, (l) => l.fx.transport))} | taxă vamă ${money(sum(data.lines, (l) => l.fx.duty))} | comision vamă ${money(sum(data.lines, (l) => l.fx.commission))}` : ""}`)] : []),
    el("h2", {}, purchase ? "Plăți" : "Încasări"),
    grid([date("Data", "date"), text("Număr", "number"), { title: "Cont", show: (p) => p.account ?? "stornare" },
      amount(`Stins (${doc.currency})`, (p) => p.settled), amount("Lei la curs de înregistrare", (p) => p.booked), amount("Lei plătiți", (p) => p.cash)], data.fx_payments));
    if (state.details) showPaid(); else paid.replaceChildren();
  };

  const selected = (work) => () => (current ? work(current) : say("Selectați un document", true));
  const showTools = async () => {
    const tools = await documentTools({ get current() { return current; }, direction, rows, holder, reload, warehouses, line: () => selectedLine, currency: true });
    const printing = tools.buttons.filter((b) => /^Tipărire/.test(b.textContent));
    prints.replaceChildren(...printing);
    toolBar.replaceChildren(...tools.buttons.filter((b) => !printing.includes(b)));
    toolNote.replaceChildren(tools.note);
  };
  const buttons = {
    add: button("_Adaug", () => editHeader(null)),
    change: button("_Modific", selected(async (d) => {
      const data = await book("GET", `/fx/documents/${d.id}`);
      editHeader({ ...data.fx, ...data.document });
    })),
    remove: button("_Șterg", selected(async (d) => {
      if (!await ask(`Ștergeți documentul ${d.number} ${d.partner_name}?`)) return;
      await book("DELETE", `/documents/${d.id}`);
      await reload();
    })),
    validate: button("_Validez", selected(async (d) => {
      if (!(await chooseBefore(d.id))) return;
      const report = await book("POST", "/documents/validation", { ids: [d.id] });
      await reload();
      say(report.warnings.length ? report.warnings.join("\n") : "Validat");
      await offerDeferrals(d.id);
    })),
    undo: button("_Devalidez", selected(async (d) => {
      await book("POST", `/documents/${d.id}/devalidation`, { delete_payments: false },
        async () => ({ delete_payments: await ask("Ștergeți și plățile înregistrate?") }));
      await reload();
    })),
    pay: button(side.pay, selected(payment)),
    storno: button("Stor_nez", selected(async (d) => {
      const copy = await book("POST", `/documents/${d.id}/storno`, {});
      state.id = copy.id;
      await reload();
      const outside = copy.date < app.from || copy.date > app.to;
      say(`S-a creat documentul ${copy.number}, nevalidat${outside ? ", dar data lui nu este în intervalul afișat" : ""}`);
    })),
    note: button("N._C.", selected(async (d) => {
      const entries = await book("GET", `/documents/${d.id}/entries`);
      holder.replaceChildren(el("h2", {}, "Nota contabilă"), entryGrid(withHeaders(entries)));
    })),
    settle: button("Reglare stornare", selected((d) => stornoPanel(holder, d, reload))),
    etransport: button("e-Transport", selected(async (d) => {
      app.transportId = (await book("POST", `/transports/from-document/${d.id}`, {})).id;
      await open("etransport");
    })),
  };
  const update = () => {
    const validated = Boolean(current?.validated);
    buttons.change.disabled = buttons.remove.disabled = validated;
    for (const name of ["undo", "storno", "note"]) buttons[name].disabled = !validated;
    buttons.validate.disabled = validated;
    buttons.pay.disabled = !(validated && cents(current.unpaid_fx) !== 0);
    buttons.settle.hidden = !(current && cents(current.total) < 0);
    buttons.settle.disabled = !(current && (!validated || cents(current.unpaid_fx) < 0));
  };

  const table_ = grid([
    lockColumn,
    ...(purchase ? [text("Nr. int.", "internal")] : [{ title: "Tip", show: (d) => (d.type ? kindName(d.type) : "") }]),
    text("Nr. doc.", "number"), text("Cod", "partner_code"), { title: side.partner, show: (d) => d.partner_name, tip: (d) => partnerNote(d.partner) },
    ...(purchase ? [{ title: "Tip", show: (d) => (d.type ? kindName(d.type) : "") }] : []), flag("TVA I", "cash_vat"), date("Data", "date"), date("Scadent", "due"), text("Moneda", "currency"),
    { title: "Curs", num: true, key: purchase ? "reception_rate" : undefined, show: (d) => rateText(purchase ? d.reception_rate : d.rate) },
    amount("Valoare (valută)", (d) => d.value_fx), amount("Valoare (lei)", (d) => d.value),
    ...(shared ? [amount("Repartizat (lei)", (d) => distributed.get(String(d.id)) ?? "0.00")] : []), ...(purchase ? [] : [amount("TVA (valută)", (d) => d.vat_fx)]), amount("TVA", (d) => d.vat),
    amount("Total (lei)", (d) => sum([d.total, d.charges, distributed.get(String(d.id)) ?? "0.00"], (v) => v)),
    amount("Neachitat (valută)", (d) => d.unpaid_fx), { ...flag("Validat", "validated"), class: "more" }, text("Informații suplimentare", "notes"),
    ...ifAny(agents, () => ({ title: "Agent", show: (d) => nameOf(agents, d.agent) })),
    ...(purchase ? [] : [amount("Adaos", (d) => markups.get(d.id) ?? "0.00")]),
    text("ID SPV", "spv_id")], rows, {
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
  const validateShown = button("Validez toate filtrate", async () => {
    const ids = rows.filter((d) => !d.validated).map((d) => d.id);
    if (!ids.length) return say("Nu există documente nevalidate în listă", true);
    for (const id of ids) if (!(await chooseBefore(id))) return undefined;
    const report = await book("POST", "/documents/validation", { ids });
    await reload();
    say(report.warnings.length ? report.warnings.join("\n") : "Validat");
  });
  show(root, side.title, period(() => reload(), quickSearch(() => table_)),
    el("div", { class: "bar" }, ...["add", "change", "remove", "validate", "pay", "storno", "settle", "note"].map((name) => buttons[name]), prints, buttons.undo, detailsButton(paid, state, () => showPaid())),
    el("div", { class: "bar filters" }, validateShown, buttons.etransport), holder, sided(table_, paid, state), toolNote, toolBar, detail,
    el("datalist", { id: "currency-list" }, ...currencies.map((c) => el("option", { value: c }))));
}

const registers = {
  cashFx: ["Registru de casă - valută", "5314", "cash"],
  advancesFx: ["Jurnal de deconturi - valută", "542", "advances"],
  bankFx: ["Jurnal de bancă - valută", "5124", "bank"],
};

async function register(root, name) {
  const [title, main, kind] = registers[name];
  const accounts = app.accounts.filter((a) => a.symbol === main || a.symbol.startsWith(`${main}.`));
  // An advance account is kept in lei or in currency: offer first the ones in currency.
  const held = kind === "advances" ? await book("GET", "/currency-advances") : [];
  const account = accounts.some((a) => a.symbol === app.registers[name]) ? app.registers[name]
    : (accounts.find((a) => held.includes(a.symbol)) ?? accounts[0]).symbol;
  const data = await book("GET", `/fx/register${query({ account, from: app.from, to: app.to })}`);
  const projects = await book("GET", "/groups/projects");
  const marked = new Map(projects.length ? await book("GET", `/entry-projects${query({ from: app.from, to: app.to })}`) : []);
  const [opened, source] = await Promise.all([book("GET", "/fx/opening"), rateName()]);
  // An account keeps one currency; it is named when everything on it says the same.
  const used = new Set([...data.days.flatMap((d) => d.currencies.map((c) => c.currency)), ...data.lines.map((l) => l.fx?.currency),
    ...opened.filter((r) => r.account === account).map((r) => r.currency)].filter(Boolean));
  const kept = used.size === 1 ? [...used][0] : "";
  const inTitle = (words) => (kept ? `${words} (${kept})` : `${words} - val`);
  let day = data.days.some((d) => d.date === app.day) ? app.day : data.days.at(-1)?.date;
  const currency_ = data.days.at(-1)?.currencies[0]?.currency;
  const lower = el("div");
  const holder = el("div");
  const reload = () => open(app.screen);
  // The line that a jump from elsewhere names, only for this first drawing.
  const jumped = app.line;
  delete app.line;
  let line = null;

  // The line editor with the fields of the reference program; `old` is the line that is changed.
  const editor = (old = null) => {
    const settlement = el("div", { class: "wide" });
    // A box that stands empty draws no frame under the row.
    const difference = el("div", { class: "note wide" });
    const other_currency = el("div", { class: "bad wide", role: "status" });
    let partners = [];
    let rows = [];
    let side = null;
    let note = () => "";
    const form = panel(holder, null, [
      leading(field("Data", "date", old?.date ?? (day && day >= app.from ? day : newDate()), { type: "date", required: true })),
      field("Nr. doc.", "number", old?.document ?? ""),
      field("Monedă", "currency", old?.fx.currency ?? currency_ ?? "EUR", { list: "currency-list", required: true }),
      field("Curs", "rate", old ? rateText(old.fx.rate) : "", { inputmode: "decimal", placeholder: source, title: "Gol: cursul publicat în ultima zi bancară dinaintea datei" }),
      // Both sides start as the account of the register, as in the reference program; one is typed over.
      field("Cont debit", "debit", old?.debit ?? account, { list: "account-list" }),
      field("Cont credit", "credit", old?.credit ?? account, { list: "account-list" }),
      field("Suma în valută", "amount", old?.fx.amount ?? "", { inputmode: "decimal" }),
      choice("Terț", "partner", [["", ""]], ""),
      field("Explicație", "explanation", old?.explanation ?? ""),
      ...ifAny(projects, () => lookup("Proiect", "project", projects, old ? marked.get(old.id) ?? null : null)),
      settlement,
      difference,
      other_currency,
    ], async (v) => {
      const settle = rows.filter((r) => r.input.value.trim()).map((r) => ({ document: r.d.id, amount: typed(r.input.value), paid: r.paid.value.trim() ? typed(r.paid.value) : null }));
      await book(old ? "PUT" : "POST", `/fx/register${old ? `/${old.id}` : ""}`, {
        account, date: v.date, number: v.number, currency: v.currency, rate: v.rate ? raw(v.rate) : null,
        debit: v.debit, credit: v.credit, amount: typed(v.amount), explanation: v.explanation, partner: idOrNull(v.partner), settle, project: idOrNull(v.project ?? ""),
      });
      app.day = v.date;
      await reload();
      say("Linia a fost salvată");
    });
    const input = (n) => form.querySelector(`[name=${n}]`);
    const partnerField = input("partner").parentElement;
    partnerField.hidden = true;
    const other = () => (input("debit").value.trim() === account ? "credit" : "debit");
    const invoices = guarded(async () => {
      rows = [];
      settlement.replaceChildren();
      const partner = partners.find((p) => p.id === Number(input("partner").value));
      input("partner").title = note(partner?.id);
      if (!partner) return;
      input(other()).value = partner.account;
      const direction = side === "suppliers" ? "in" : "out";
      const documents = (await book("GET", `/fx/documents${query({ direction, partner: partner.id })}`)).filter((d) => d.validated && cents(d.unpaid_fx) !== 0);
      rows = documents.map((d) => ({ d, input: small(`Achitat ${d.number}`), paid: small(`Plătit ${d.number}`) }));
      settlement.replaceChildren(el("h2", {}, "Detalii"), table(["Data", "Număr", "Moneda", "Neachitat", "Achitat (moneda facturii)", "Plătit (dacă diferă moneda)"],
        rows.map((r) => [roDate(r.d.date), r.d.number, r.d.currency, money(r.d.unpaid_fx), r.input, r.paid])));
      for (const r of rows) r.input.addEventListener("input", differs);
      await differs();
    });
    // What the invoices paid in their own currency gain or lose at the rate of the line.
    let asked = 0;
    const differs = guarded(async () => {
      const turn = (asked += 1);
      const v = values(form);
      const rate = v.rate ? Number(typed(raw(v.rate))) : Number((await rateOf(v.currency.toUpperCase(), v.date))?.rate ?? 0);
      if (turn !== asked) return;
      const same = rows.filter((r) => r.d.currency === v.currency.toUpperCase() && r.input.value.trim());
      const gap = same.reduce((all, r) => all + Number(typed(r.input.value)) * (rate - Number(side === "suppliers" ? r.d.reception_rate : r.d.rate)), 0);
      const gain = side === "suppliers" ? -gap : gap;
      difference.textContent = rate && same.length ? `Diferențe de curs: ${money(Math.abs(gain).toFixed(2))} lei (${gain < 0 ? "cheltuială" : "venit"})` : "";
    });
    const accountsChanged = (changed) => guarded(async () => {
      const value = input(changed).value.trim();
      const opposite = changed === "debit" ? "credit" : "debit";
      if (value && value !== account) input(opposite).value = account;
      const symbol = input(other()).value.trim();
      const wanted = symbol.startsWith("401") ? "suppliers" : symbol.startsWith("4111") ? "customers" : null;
      const changedSide = wanted !== side;
      if (changedSide) {
        side = wanted;
        partners = wanted ? await book("GET", `/${wanted}`) : [];
        note = wanted ? await partnerNotes(wanted) : () => "";
        partnerField.hidden = !wanted;
        input("partner").replaceChildren(el("option", { value: "" }, ""), ...partners.map((p) => el("option", { value: p.id, ...optionData(p) }, `${p.code} ${p.name}`)));
      }
      // The account of a partner names it.
      const found = partners.find((p) => p.account === symbol);
      const chosen = found && Number(input("partner").value) !== found.id;
      if (chosen) input("partner").value = String(found.id);
      if (chosen || changedSide) await invoices();
      if (chosen) sayNotes(input("partner"));
    });
    for (const name of ["debit", "credit"]) input(name).addEventListener("change", accountsChanged(name));
    input("partner").addEventListener("change", invoices);
    for (const name of ["rate", "currency", "date"]) input(name).addEventListener("change", differs);
    const warn = () => {
      const typed_ = input("currency").value.trim().toUpperCase();
      other_currency.textContent = kept && typed_ && typed_ !== kept ? `Contul ${account} ține ${kept}. O sumă în ${typed_} se ține pe un cont analitic separat.` : "";
    };
    input("currency").addEventListener("input", warn);
    if (old) accountsChanged(other())();
    return input;
  };

  const opening = async () => {
    const rows = await book("GET", "/fx/opening");
    const own = rows.find((r) => r.account === account);
    panel(holder, `Sold în valută al contului ${account}`, [
      el("p", { class: "note wide" }, "Suma în valută care corespunde soldului inițial în lei al contului."),
      field("Monedă", "currency", own?.currency ?? "EUR", { list: "currency-list" }),
      field("Suma (valută)", "amount", own?.amount ?? "0.00", { inputmode: "decimal" }),
    ], async (v) => {
      await book("PUT", "/fx/opening", { account, currency: v.currency, amount: typed(v.amount) });
      await reload();
    });
  };

  // The currency columns: one figure when the account keeps one currency, as it should.
  const inCurrency = (title_, key) => ({ title: title_, num: true, show: (d) => {
    const shown = d.currencies.length === 1 ? money(d.currencies[0][key]) : d.currencies.map((c) => `${money(c[key])} ${c.currency}`).join("; ");
    return key === "closing" && d.currencies.some((c) => Number(c[key]) < 0) ? el("span", { class: "bad" }, shown) : shown;
  } });
  // A line with no currency, such as a revaluation, shows zeros, as in the reference program.
  const onLine = (work) => () => (line ? work(line) : say("Selectați o linie", true));
  const showDay = () => {
    line = data.lines.find((l) => l.date === day && l.id === jumped) ?? null;
    lower.replaceChildren(el("h2", {}, day ? `Operațiuni din ${roDate(day)}` : "Nicio operațiune în interval"),
      el("div", { class: "bar" },
        button("Adaug linie", () => editor(), { "data-key": "l" }),
        button("Modific linia", onLine((l) => (l.fx ? editor(l) : say("Linia nu are sumă în valută", true)))),
        button("Șterg linia", onLine(async (l) => {
          if (!await ask(`Ștergeți linia ${l.document} în sumă de ${money(l.amount)} lei?`)) return;
          await book("DELETE", `/treasury/lines/${l.id}`);
          await reload();
        }))),
      grid([text("Nr. doc.", "document"), text("Cont debit", "debit"), text("Cont credit", "credit"),
        { title: "Suma în valută", num: true, show: (l) => money(l.fx?.amount ?? "0.00") },
        { title: "Moneda", show: (l) => l.fx?.currency ?? "" }, { title: "Curs", num: true, show: (l) => (l.fx ? rateText(l.fx.rate) : "0.0000") },
        amount("Suma", (l) => l.amount), { ...amount("TVA Î/P", (l) => l.vat), hint: "TVA din încasarea (Î) sau din plata (P) de pe linie" }, text("Explicație", "explanation"),
        ...ifAny(projects, () => ({ title: "Proiect", show: (l) => nameOf(projects, marked.get(l.id)) }))],
      data.lines.filter((l) => l.date === day), { selected: (l) => l === line, remember: (l) => { line = l; } }));
  };
  const upper = grid([date("Data", "date"), inCurrency(inTitle("Sold inițial zi"), "opening"), inCurrency(inTitle("Încasări"), "receipts"),
    inCurrency(inTitle("Plăți"), "payments"), inCurrency(inTitle("Sold final zi"), "closing"),
    amount("Sold inițial zi", (d) => d.opening), amount("Încasări", (d) => d.receipts), amount("Plăți", (d) => d.payments),
    { title: "Sold final zi", num: true, show: (d) => (Number(d.closing) < 0 ? el("span", { class: "bad" }, money(d.closing)) : money(d.closing)), sort: (d) => Number(d.closing) }],
  data.days, { selected: (d) => d.date === day, onselect: (d) => { day = app.day = d.date; showDay(); } });
  showDay();
  const print = () => {
    const withLines = data.days.filter((d) => data.lines.some((l) => l.date === d.date));
    panel(holder, title, [choice("Tipăresc", "what", [["day", day ? `Ziua ${roDate(day)}` : "Ziua selectată"], ["period", "Toată perioada"]], "day")],
      (v) => printSheet(currencyRegisterSheet(title, account, data, v.what === "day" ? withLines.filter((d) => d.date === day) : withLines)), "_Tipărire");
  };
  // Laid out as the registers in lei: the account at the left of the days.
  const accountChoice = choice("Cont contabil", "account", accounts.map((a) => [a.symbol, a.symbol]), account);
  const select = accountChoice.querySelector("select");
  select.disabled = accounts.length === 1;
  select.addEventListener("change", guarded(() => { app.registers[name] = select.value; return reload(); }));
  // A day comes with its first line, so the date is asked first.
  const addDay = () => {
    const date_ = editor()("date");
    date_.focus();
    date_.select?.();
  };
  show(root, title,
    period(reload),
    el("div", { class: "bar" }, button("_Adaug", addDay), ...dayButtons(holder, account, () => day, reload), button("Sold în valută", opening)),
    cashButtons(holder, {
      name: kind, account, data: null, day: () => null, line: () => line, reload, currency: currency_, print, foreign: true,
    }),
    holder,
    el("div", { class: "sided" }, el("div", { class: "account" }, accountChoice, el("strong", {}, `${accounts.find((a) => a.symbol === account)?.name ?? ""}${kept ? ` (${kept})` : ""}`)), upper),
    lower, el("datalist", { id: "currency-list" }, ...currencies.map((c) => el("option", { value: c }))));
  if (line) lower.querySelector(".grid").model.sight();
}

/** The public file of the bank; nothing of the company is sent. */
function bnrBar(reload) {
  const year = el("input", { "aria-label": "Anul cursurilor", inputmode: "numeric", size: 5, placeholder: "an" });
  return el("div", { class: "bar" }, button("Preluare curs valutar: bnr.ro", async () => {
    const count = await book("POST", "/rates/bnr", { year: year.value.trim() ? Number(year.value) : null });
    await reload();
    say(`Cursuri preluate: ${count}`);
  }), el("label", {}, "Anul (gol: ultimele 10 zile)", year));
}

async function rates(root) {
  const [rows, source] = await Promise.all([book("GET", "/rates"), rateSourceBar(() => open("rates"))]);
  const holder = el("div");
  const reload = () => open("rates");
  let chosen = null;
  const file = el("input", { type: "file", accept: ".xml,text/xml", "aria-label": "Fișier XML BNR", onchange: guarded(async (event) => {
    const [picked] = event.target.files;
    if (!picked) return;
    if (picked.size > 1_500_000) return say("Fișierul este prea mare", true);
    const count = await book("POST", "/rates/import", { xml: await picked.text() });
    await reload();
    say(`Cursuri preluate: ${count}`);
  }) });
  show(root, "Cursuri valutare",
    source.nodes,
    el("p", { class: "note" }, "Data este data publicării de către BNR. O operațiune folosește cursul publicat în ultima zi bancară anterioară; reevaluarea lunară, pe cel din ultima zi bancară a lunii. Fișierul zilnic: https://curs.bnr.ro/nbrfxrates.xml"),
    el("div", { class: "bar" },
      button("_Adaug", () => panel(holder, null, [
        field("Data publicării", "date", newDate(), { type: "date", required: true }), field("Moneda", "currency", "EUR", { list: "rate-currencies", placeholder: "ex. EUR, USD", required: true }), field("Curs", "rate", "", { inputmode: "decimal", required: true }),
        el("datalist", { id: "rate-currencies" }, ...[...new Set(["EUR", "USD", "GBP", "CHF", ...rows.map((r) => r.currency)])].map((c) => el("option", { value: c }))),
      ], async (v) => {
        await book("POST", "/rates", { currency: v.currency, date: v.date, rate: raw(v.rate) });
        await reload();
        say("Cursul a fost salvat");
      })),
      button("_Șterg", async () => {
        if (!chosen) return say("Selectați un curs", true);
        await book("POST", "/rates/removal", { currency: chosen.currency, date: chosen.date });
        await reload();
      }),
      // Only when asked, or by the automatic option of an Admin.
      source.fetch,
      el("label", {}, "Import fișier BNR (XML)", fileField(file))),
    bnrBar(reload),
    holder,
    grid([date("Data publicării", "date"), text("Moneda", "currency"), { title: "Curs", num: true, show: (r) => rateText(r.rate) },
      { title: "Sursa", show: (r) => ({ bnr: "BNR", ecb: "BCE" }[r.source] ?? "introdus manual") }], rows, { remember: (r) => { chosen = r; } }));
}

/** `Situație diferențe curs valutar`: by currency and synthetic account, with their totals. */
function differenceSheet(rows, month) {
  const end = new Date(Number(month.slice(0, 4)), Number(month.slice(5)), 0);
  const total = (list, key) => money((list.reduce((s, r) => s + Math.round(Number(r[key]) * 100), 0) / 100).toFixed(2));
  const sums = (list) => ["balance_lei", "balance_fx", "recomputed", "difference"].map((key) => total(list, key));
  const unique = (values) => [...new Set(values)];
  const line = (cells, strong) => el("tr", {}, ...cells.map((c, i) => el(strong ? "th" : "td", { class: i > 1 ? "num" : "" }, c)));
  const synthetic = (r) => r.account.split(".")[0];
  const { name, tax_code: code, trade_register: register } = app.firm;
  printSheet(el("p", {}, [name, code && `c.f. ${code}`, register && `r.c. ${register}`].filter(Boolean).join(", ")), el("h1", {}, "Situație diferențe de curs valutar"), el("p", {}, roDate(iso(end))),
    ...unique(rows.map((r) => r.currency)).sort().map((currency) => {
      const mine = rows.filter((r) => r.currency === currency);
      return el("section", {}, el("h2", {}, `Valuta ${currency}, curs ${rateText(mine[0].rate)}`), el("table", {},
        el("thead", {}, line(["Cont", "Denumire", "Sold (lei)", `Sold (${currency})`, "Sold recalculat (lei)", "Diferențe"], true)),
        el("tbody", {}, ...unique(mine.map(synthetic)).flatMap((account) => {
          const of = mine.filter((r) => synthetic(r) === account);
          return [...of.map((r) => line([r.account, r.name, ...sums([r])])), line(["", `Total ${account}`, ...sums(of)], true)];
        }), line(["", `Total ${currency}`, ...sums(mine)], true))));
    }),
    el("p", {}, el("strong", {}, `Total general: sold ${total(rows, "balance_lei")} lei, recalculat ${total(rows, "recomputed")} lei, diferențe ${total(rows, "difference")} lei`)));
}

async function revaluation(root) {
  let state = await book("GET", "/fx/revaluation");
  const missing = !state.done && state.currencies.some(([, rate]) => !rate);
  if (missing && (await fetchMissingRates())) state = await book("GET", "/fx/revaluation");
  const reload = () => open("revaluation");
  const holder = el("div");
  const note = el("div");
  // A validated month keeps its table and its rates on the screen.
  let found = state.done ? await book("GET", "/fx/revaluation/validated") : [];
  let boxes = [];
  const used = new Map(found.map((r) => [r.currency, r.rate]));
  const inputs = (used.size ? [...used] : state.currencies).map(([currency, rate]) => ({ currency, input: small(`Curs ${currency}`, rate ? rateText(rate) : "", { inputmode: "decimal", readonly: state.done }) }));
  const chosenRates = () => Object.fromEntries(inputs.filter((i) => i.input.value.trim()).map((i) => [i.currency, raw(i.input.value)]));
  const draw = () => {
    boxes = found.map((r) => tickBox(`Preluat ${r.account}`, r.taken ?? true));
    for (const box of boxes) box.disabled = state.done;
    holder.replaceChildren(table(["Cont", "Denumire", "Monedă", "Sold (valută)", "Sold (lei)", "Sold recalculat", "Diferențe", "Preluat"],
      found.map((r, i) => [r.account, r.name, r.currency, money(r.balance_fx), money(r.balance_lei), money(r.recomputed), money(r.difference), boxes[i]])));
  };
  const load = async () => {
    found = await book("POST", "/fx/revaluation/preview", { rates: chosenRates() });
    draw();
  };
  if (found.length) draw();
  const rates_ = table(["Moneda", "Curs la sfârșitul lunii"], inputs.map((i) => [i.currency, i.input]));
  // Why the buttons are grey is said where the rates would stand.
  if (!inputs.length) rates_.append(el("p", { class: "empty" }, "Nu există solduri în valută la sfârșitul lunii."));
  show(root, `Calcul diferențe de curs - ${monthTitle(state.month)}`,
    el("h2", {}, "Cursuri de referință"),
    rates_,
    el("div", { class: "bar" },
      button("_Actualizare date", load, { disabled: state.done || !inputs.length }),
      button("_Validez", async () => {
        if (!found.length) await load();
        await book("POST", "/fx/revaluation", { rates: chosenRates(), accounts: found.filter((_, i) => boxes[i].checked).map((r) => r.account) });
        await reload();
        say("Diferențele de curs au fost înregistrate");
      }, { class: "main", disabled: state.done || !inputs.length }),
      button("_Situație...", () => {
        // Only what is booked, as the ticks say.
        const rows = found.filter((_, i) => boxes[i].checked);
        if (rows.length) differenceSheet(rows, state.month); else say(state.done ? "Luna a fost validată fără tabel sau fără conturi preluate" : "Actualizați datele", true);
      }),
      button("N._C.", async () => {
        const entries = await book("GET", "/fx/revaluation/entries");
        note.replaceChildren(el("h2", {}, "Nota contabilă"), entryGrid(entries));
      }, { disabled: !state.done }),
      button("_Devalidez", async () => { await book("DELETE", "/fx/revaluation"); await reload(); }, { disabled: !state.done }),
      button("Închidere lună", () => open("closing"))),
    holder, note);
}

export const currency = {
  purchasesFx: (root) => documents(root, "in"),
  salesFx: (root) => documents(root, "out"),
  cashFx: (root) => register(root, "cashFx"),
  advancesFx: (root) => register(root, "advancesFx"),
  bankFx: (root) => register(root, "bankFx"),
  rates,
  revaluation,
};
