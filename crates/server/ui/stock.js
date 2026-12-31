// Stock documents (one screen for all kinds) and the stock and commercial reports.
import { lockColumn } from "./icons.js";
import { chooseProject, importProducts } from "./goods.js";
import { chooseBefore, chooseLot, choosesStock, chosenText } from "./lots.js";
import { boxes, periodOf, pick, spanOf } from "./report.js";
import { openingStock } from "./opening-stock.js";
import { productionOrders } from "./production-orders.js";
import { managementPrints, printCard, printCards, productionReport } from "./stock-reports.js";
import { raw } from "./panel.js";
import { stockExport } from "./online.js";
import { priceChanges } from "./prices.js";
import { lineTools, reportTools, statusTools, visible, differences } from "./stock-tools.js";
import { amount, app, ask, book, button, check, choice, date, decimal, el, entryGrid, field, flag, grid, guarded, idOrNull, ifAny, iso, lookup, money, newDate, nameOf, open, period, query, quickSearch, refused, roDate, say, short, show, summed as zeros, text, typed, until, values, optionData, must } from "./ui.js";

// `fields` are the inputs of a line. `product` is the label of the preset price, for a
// document whose header names an item.
const kinds = {
  transfer: { title: "Transferuri", warehouse: "Gestiune predătoare", target: true, fields: ["item", "quantity", "target", "price"], price: "Preț vânzare + TVA" },
  consumption: { title: "Bonuri de consum", fields: ["item", "quantity"], usable: (t) => t.consumable },
  production: { title: "Producție", product: "Preț prestabilit", produced: true, fields: ["type", "item", "place", "quantity"], usable: (t) => t.consumable, lines: "Consumuri", place: "Gestiune descărcare", fill: "Consumuri din rețetă" },
  count: { title: "Inventariere", fields: ["item", "quantity", "price", "sale"], quantity: "Stoc faptic", price: "Preț", fill: "Completează stocul scriptic" },
  use: { title: "Dare în folosință obiecte de inventar", fields: ["item", "quantity"], usable: (t) => t.account?.startsWith("303") },
  scrap: { title: "Casare obiecte de inventar", fields: ["item", "quantity"], usable: (t) => t.account?.startsWith("303"), fill: "Cele folosite de peste un an" },
  disassembly: { title: "Dezmembrări", product: "", fields: ["type", "item", "place", "quantity", "price", "value"], lines: "Încărcări", place: "Gestiune încărcare", price: "Preț de încărcare" },
  special: { title: "Operații speciale", fields: ["item", "operation", "quantity", "price", "value", "account"], price: "Preț" },
  adjustment: { title: "Reglări descărcare", fields: ["item", "adjusted"], fill: "Completare automată" },
};
const countTypes = [["", "Standard"], ["to_payer", "Trecere de la neplătitor la plătitor de TVA"], ["to_non_payer", "Trecere de la plătitor la neplătitor de TVA"], ["intermittent", "Trecere la metoda inventarului intermitent"]];

const quantityOf = (title, key) => ({ title, num: true, show: (r) => (r[key] === null ? "" : short(r[key], 3)), sort: (r) => Number(r[key]) });
/** A quantity that moved: nothing stands where nothing did. */
const moved = (title, key) => ({ ...quantityOf(title, key), show: (r) => (Number(r[key]) ? short(r[key], 3) : "") });
const total = (rows, key) => (rows.reduce((s, r) => s + Math.round(Number(r[key]) * 100), 0) / 100).toFixed(2);
const summed = (title, key) => zeros(title, (r) => r[key], (rows) => total(rows, key));
/** What the first entry of a list says: everything of that kind. */
const everything = { warehouse: "Toate gestiunile", item_type: "Toate tipurile", item: "Toate articolele", supplier: "Toți furnizorii", group: "Toate grupele", unit: "Toate", vat: "Toate cotele", activity: "Toate activitățile", lot: "Toate loturile" };
const optional = (name, rows, value) => pick(name[1], name[0], everything[name[0]] ?? "Toate", rows, value);
const named = (rows) => rows.map((r) => [String(r.id ?? r.code), `${r.code} ${r.name}`, r]);
const price = (value) => (value === null || value === undefined ? "" : money(short(value, 2)));
// A quantity or a price as typed: unlike money, `0.010` has a decimal dot.
const number = (text) => Number(raw(text).replace(/\s/g, "").replace(",", "."));

/** As the reference program, after a no to negative stock: whether each short component leaves the note. */
async function dropShort(id, reload) {
  const { short } = await book("GET", `/stock-documents/${id}/goods`);
  for (const line of short) {
    const answer = await ask(`Articol fără stoc: eliminați ${line.name} (${line.code}) din consumuri?`);
    if (answer === null) break;
    if (answer) await book("DELETE", `/stock-documents/${id}/lines/${line.line}`);
  }
  await reload();
}

/** Asks whether the alternatives of a recipe take the place of what is missing. */
async function offerAlternatives(id, reload) {
  const { substitutions } = await book("GET", `/stock-documents/${id}/goods`);
  if (!substitutions.length) return;
  const list = substitutions.map((s) => `${s.component_name} → ${s.alternative_name} (${short(s.quantity)})`).join("\n");
  if (!(await ask(`Nu există stoc pentru toate componentele. Folosiți articolele alternative?\n${list}`))) return;
  await book("POST", `/stock-documents/${id}/alternatives`, {});
  await reload();
}

async function stockDocuments(root, kind, tabs = []) {
  const spec = kinds[kind];
  const [warehouses, items, types, activities, projects] = await Promise.all(["/warehouses", "/items", "/item-types", "/groups/activities", "/groups/projects"].map((path) => book("GET", path)));
  const all = await book("GET", `/stock-documents${query({ kind, from: app.from, to: app.to })}`);
  // The minutes of inventory objects name who has them.
  const people = ["use", "scrap"].includes(kind) ? await book("GET", "/employee-names") : [];
  const state = (app.stock[kind] ??= {});
  const holder = el("div", { class: "holder" });
  const detail = el("div");
  const reload = () => open(app.screen);
  const cancel = () => button("_Renunț", () => holder.replaceChildren());
  const save = (work) => button("_Salvez", work, { class: "main" });
  const quantityWarehouses = warehouses.filter((w) => w.kind === "quantity");
  const typeOf = (item) => types.find((t) => t.code === item.item_type);
  const stocked = items.filter((i) => !typeOf(i)?.unstocked);
  const usable = stocked.filter((i) => !spec.usable || spec.usable(typeOf(i)));
  const longCycle = app.options.long_production || app.options.variable_production;
  // A long service in progress is a product too.
  const products = (kind === "production" && longCycle ? items : stocked).filter((i) => !spec.produced || typeOf(i).produced);
  const planned = kind === "production" ? await productionOrders({ state, items, products, warehouses, holder, reload }) : null;
  const rows = planned ? planned.shown(all) : all;
  let current = rows.find((d) => d.id === state.id) ?? rows.at(-1) ?? null;
  const item = (id) => items.find((i) => i.id === id);
  const itemName = (id) => item(id)?.name ?? "";
  const itemCode = (id) => item(id)?.code ?? "";
  const warehouse = (id) => warehouses.find((w) => w.id === id);
  const warehouseName = (id) => warehouse(id)?.name ?? "";

  const editHeader = async (doc) => {
    // A hand-over starts from the chosen order: its article and its price.
    const ordered = doc ? null : planned?.current();
    const h = doc ?? { number: "", date: newDate(), warehouse: quantityWarehouses[0]?.id, target: null, item: ordered?.item ?? null, quantity: "1.000", price: ordered?.price ?? "0.0000", notes: "" };
    const countType = kind === "count" && doc ? (await book("GET", `/stock-documents/${doc.id}/goods`)).count_type : null;
    const form = el("form", { class: "form" });
    const at = quantityWarehouses;
    const variable = kind === "production" && app.options.variable_production;
    form.append(...[
      field("Nr. doc.", "number", h.number, doc ? {} : { placeholder: "automat" }),
      field("Data", "date", h.date, { type: "date", required: true }),
      planned?.open.length && !doc ? lookup("Comandă", "order", planned.open.map((o) => ({ id: o.id, code: o.number, name: itemName(o.item) })), ordered?.id) : null,
      must(lookup(spec.warehouse ?? "Gestiune", "warehouse", at, h.warehouse)),
      spec.target ? must(lookup("Gestiune primitoare", "target", warehouses, h.target)) : null,
      spec.product === undefined ? null : must(lookup("Articol", "item", products, h.item)),
      spec.product === undefined ? null : field("Cantitate", "quantity", variable && !doc ? "" : short(h.quantity), { inputmode: "decimal", placeholder: variable ? "la predare" : "", required: !variable }),
      spec.product ? field(spec.product, "price", Number(h.price) ? short(h.price, 2) : "", { inputmode: "decimal" }) : null,
      // Who receives the objects, or has them scrapped.
      ["use", "scrap"].includes(kind) ? lookup("Salariat", "employee", people, h.employee) : null,
      kind === "count" ? choice("Tip inventar", "count_type", countTypes, countType ?? "") : null,
      field("Explicație", "notes", h.notes),
      el("div", { class: "bar" }, save(async () => {
        const v = values(form);
        if (kind === "production" && !Number(raw(v.price ?? "").replace(",", ".")) && !(await ask("Nu ați completat prețul prestabilit. Sunteți sigur că nu doriți să îl completați?", true))) return form.querySelector("[name=price]").focus();
        const saved = await book(doc ? "PUT" : "POST", doc ? `/stock-documents/${doc.id}` : v.order ? `/production-orders/${v.order}/notes` : "/stock-documents", {
          kind, number: v.number, date: v.date, warehouse: idOrNull(v.warehouse), target: idOrNull(v.target),
          item: idOrNull(v.item), quantity: v.quantity || "0", price: v.price || "0", notes: v.notes,
        });
        if (kind === "count" && (v.count_type || countType)) await book("PUT", `/stock-documents/${saved.id}/count-type`, { kind: v.count_type || null });
        state.id = saved.id;
        // The person is kept beside the document. Should that fail, the saved document shows.
        if (v.employee !== undefined && v.employee !== String(doc?.employee ?? "")) {
          await book("PUT", `/stock-documents/${saved.id}/employee`, { employee: idOrNull(v.employee) }).catch(async (error) => { await reload(); throw error; });
        }
        await reload();
        const outside = saved.date < app.from || saved.date > app.to;
        say(`Documentul ${saved.number} a fost salvat${outside ? ", dar data lui nu este în intervalul afișat" : ""}`);
        if (!doc && kind === "production") await offerAlternatives(saved.id, reload);
      }), cancel()),
    ].filter(Boolean));
    form.querySelector("[name=order]")?.addEventListener("change", (event) => {
      const order = planned.open.find((o) => String(o.id) === event.target.value);
      if (!order) return;
      form.querySelector("[name=price]").value = Number(order.price) ? short(order.price, 2) : "";
      const product = form.querySelector("[name=item]");
      product.value = String(order.item);
      product.dispatchEvent(new Event("change", { bubbles: true }));
    });
    // The arrow brings back the preset price last used for the product.
    form.querySelector("[name=price]")?.addEventListener("keydown", guarded(async (event) => {
      if (event.key !== "ArrowDown") return;
      event.preventDefault();
      const chosen = values(form).item;
      const last = chosen ? await book("GET", `/last-preset-price${query({ item: chosen })}`) : null;
      if (last) event.target.value = short(last, 2);
    }));
    const product = form.querySelector("[name=item]");
    if (product) product.required = true;
    holder.replaceChildren(form);
    form.querySelector("[name=number]").focus();
  };

  const editLine = async (line, extras) => {
    const l = line ?? { item: null, warehouse: null, target: null, quantity: kind === "special" ? "1.000" : "", price: "0.0000", value: "0.00", account: "", notes: "", listed: null, sale_price: null };
    const form = el("form", { class: "form" });
    const production = kind === "production";
    const long = extras.production.long;
    const day = line ? extras.production.days[line.id]?.[0] : null;
    // Of inventory objects only what can be taken is offered, with its quantity, as in the reference program:
    // what the warehouse holds, or for a scrapping what is in use.
    let offered = usable;
    if (["use", "scrap"].includes(kind)) {
      const held = await book("GET", kind === "scrap" ? "/stock/current?in_use=true" : "/stock/current");
      const of = (id) => held.filter((s) => s.item === id && (kind === "scrap" || s.warehouse === current.warehouse)).reduce((sum, s) => sum + Number(s.quantity), 0);
      offered = usable.filter((i) => i.id === l.item || of(i.id) > 0).map((i) => ({ ...i, name: `${i.name} (${short(of(i.id).toFixed(3), 3)})` }));
    }
    const consumable = types.filter((t) => !t.unstocked && t.consumable);
    const transfer = extras.transfer_prices[line?.id];
    const inputs = {
      type: () => choice("Tip", "type", production
        ? [["", "Toate consumabilele"], ...consumable.map((t) => [t.code, `${t.code} ${t.name}`]), ["none", "Nedefinit (manoperă, amortizare)"]]
        : [["", "Toate"], ...types.filter((t) => !t.unstocked).map((t) => [t.code, `${t.code} ${t.name}`])], line ? item(l.item)?.item_type : ""),
      item: () => must(lookup("Articol", "item", offered, l.item)),
      place: () => lookup(spec.place, "warehouse", quantityWarehouses, l.warehouse),
      target: () => lookup("Articol destinație (gol: același)", "target", stocked, l.target),
      operation: () => choice("Operație", "operation", [["in", "Încărcare"], ["out", "Descărcare"]], Number(l.quantity) < 0 ? "out" : "in"),
      quantity: () => field(spec.quantity ?? "Cantitate", "quantity", l.quantity === "" ? "" : short(l.quantity.replace("-", "")), { inputmode: "decimal", required: kind !== "count" }),
      price: () => field(spec.price ?? "Preț", "price", short(kind === "count" && !Number(l.price) && l.listed ? l.listed : l.price, 2), { inputmode: "decimal" }),
      sale: () => (kind === "count" && warehouse(current.warehouse)?.at_sale_price ? field("Preț vânzare + TVA", "sale_price", l.sale_price ? short(l.sale_price, 2) : "", { inputmode: "decimal" }) : null),
      value: () => field("Valoare", "value", line && Number(l.quantity) > 0 ? l.value : "", { inputmode: "decimal" }),
      // Left empty, the value that stays without quantity is worked out.
      adjusted: () => field("Valoare scăzută din stoc", "value", line ? l.value : "", { inputmode: "decimal", placeholder: "calculată" }),
      account: () => field("Cont corespondent", "account", l.account ?? "", { list: "account-list", required: true }),
    };
    form.append(...spec.fields.map((name) => inputs[name]()).filter(Boolean),
      ...(kind === "scrap" ? [choice("Dare în folosință", "receipt", [["", "Cele mai vechi"]], "")] : []),
      ...(long ? [field("Data consumului", "date", day ?? current.date, { type: "date" })] : []),
      ...(production ? [field("Denumire cheltuială", "name", ""), field("Valoare cheltuială", "cost", "", { inputmode: "decimal" })] : []),
      ...(spec.target && state.expanded ? [field("Preț nou", "new_price", transfer ? short(transfer[0], 2) : "", { inputmode: "decimal" }), field("Valoare nouă", "new_value", transfer ? transfer[1] : "", { inputmode: "decimal" })] : []),
      field("Informații suplimentare", "notes", l.notes));
    const input = (name) => form.querySelector(`[name=${name}]`);

    if (input("type")) {
      const shown = () => {
        const type = input("type").value;
        const cost = type === "none";
        if (production) {
          for (const name of ["name", "cost"]) input(name).closest("label").hidden = !cost;
          for (const name of ["item", "warehouse", "quantity", "notes"]) input(name).closest("label").hidden = cost;
        }
        const chosen = input("item").value;
        input("item").replaceChildren(el("option", { value: "" }, ""), ...usable.filter((i) => !type || cost || i.item_type === type).map((i) => el("option", { value: i.id, ...optionData(i) }, `${i.code} ${i.name}`)));
        input("item").value = chosen;
      };
      input("type").addEventListener("change", shown);
      shown();
      if (l.item) input("item").value = String(l.item);
    }
    if (kind === "scrap") {
      // As the reference program, the scrapping can name the voucher that put the objects into use.
      const load = async () => {
        const chosen = values(form).item;
        const held = chosen ? await book("GET", `/goods/available${query({ item: chosen, warehouse: 0 })}`) : [];
        input("receipt").replaceChildren(el("option", { value: "" }, "Cele mai vechi"), ...held.filter((h) => h.receipt)
          .map((h) => el("option", { value: h.receipt }, `nr. ${h.number} din ${roDate(h.date)}: ${short(h.quantity)} x ${price(h.price)}`)));
        input("receipt").value = extras.choices[l.id]?.receipt ?? "";
      };
      input("item").addEventListener("change", guarded(load));
      await load();
    }
    if (kind === "special") {
      // The account that stands against the stock is proposed from the type of the article.
      input("item").addEventListener("change", () => {
        const chosen = item(Number(input("item").value));
        input("account").value = types.find((t) => t.code === chosen?.item_type)?.expense_account ?? input("account").value;
      });
      const fromPrice = () => {
        const v = values(form);
        const value = number(v.quantity) * number(v.price);
        input("value").value = v.operation === "out" || !value ? "" : value.toFixed(2);
      };
      // A load is proposed at the last price of receipt; a discharge costs by the method.
      const propose = guarded(async () => {
        const v = values(form);
        input("price").readOnly = input("value").readOnly = v.operation === "out";
        if (!v.item || v.operation === "out") return fromPrice();
        let known = await book("GET", `/last-receipts${query({ item: v.item, warehouse: current.warehouse })}`);
        if (!known.length) known = await book("GET", `/last-receipts${query({ item: v.item })}`);
        if (known.length && values(form).item === v.item) {
          input("price").value = short(known[0].price, 2);
          fromPrice();
        }
      });
      input("item").addEventListener("change", propose);
      input("operation").addEventListener("change", propose);
      for (const name of ["quantity", "price"]) input(name).addEventListener("input", fromPrice);
      input("value").addEventListener("input", () => {
        const v = values(form);
        const quantity = number(v.quantity);
        if (quantity) input("price").value = short((Number(typed(v.value)) / quantity).toFixed(4), 2);
      });
    }
    // A load of a disassembly can be typed by its value; the price follows.
    if (kind === "disassembly") {
      input("value").addEventListener("input", () => {
        const v = values(form);
        if (number(v.quantity)) input("price").value = short((Number(typed(v.value)) / number(v.quantity)).toFixed(4), 2);
      });
      for (const name of ["price", "quantity"]) input(name).addEventListener("input", () => { input("value").value = ""; });
    }
    if (spec.target && state.expanded) {
      const quantity = () => number(values(form).quantity);
      input("new_price").addEventListener("input", () => { input("new_value").value = input("new_price").value ? (quantity() * number(input("new_price").value)).toFixed(2) : ""; });
      input("new_value").addEventListener("input", () => { if (quantity()) input("new_price").value = input("new_value").value ? short((Number(typed(input("new_value").value)) / quantity()).toFixed(4), 2) : ""; });
    }
    const receiving = warehouse(current.target);
    if (spec.target && receiving && (receiving.at_sale_price || receiving.kind === "value")) {
      // The sale prices of the article in "Articole": its own and the second general one.
      const offered = el("datalist", { id: "sale-prices" });
      form.append(offered);
      input("price").setAttribute("list", offered.id);
      const propose = guarded(async () => {
        const chosen = item(Number(values(form).target || values(form).item));
        if (!chosen) return;
        const general = await book("GET", `/goods/general-prices${query({ item: chosen.id })}`);
        const all = [chosen.price_with_vat, ...general].filter((p) => Number(p));
        offered.replaceChildren(...all.map((p) => el("option", { value: short(p, 2) })));
        if (all.length && !Number(input("price").value)) input("price").value = short(all[0], 2);
      });
      for (const name of ["item", "target"]) input(name).addEventListener("change", propose);
      await propose();
    }

    form.append(el("div", { class: "bar" }, save(async () => {
      const v = values(form);
      if (production && v.type === "none") {
        await book("POST", `/stock-documents/${current.id}/production-costs`, { id: null, date: v.date ?? current.date, name: v.name, value: typed(v.cost) });
        await reload();
        return say("Cheltuiala a fost salvată");
      }
      const quantity = v.quantity === undefined ? "0" : raw(v.quantity);
      const saved = await book(line ? "PUT" : "POST", `/stock-documents/${current.id}/lines${line ? `/${line.id}` : ""}`, {
        item: Number(v.item), warehouse: idOrNull(v.warehouse ?? ""), target: idOrNull(v.target ?? ""),
        quantity: v.operation === "out" ? `-${quantity}` : quantity, price: v.price || "0",
        value: v.value ? typed(v.value) : null, account: v.account || null, notes: v.notes,
        sale_price: v.sale_price || null, date: v.date || null,
      });
      if (v.receipt !== undefined) await book("PUT", `/stock-documents/${current.id}/lines/${saved}/stock-choice`, { receipt: v.receipt });
      if (v.new_price !== undefined && (v.new_price || transfer)) {
        await book("PUT", `/stock-documents/${current.id}/lines/${saved}/transfer-price`, { price: v.new_price || null, value: v.new_value ? typed(v.new_value) : null });
      }
      await reload();
      say("Linia a fost salvată");
    }), cancel()));
    const article = form.querySelector("[name=item]");
    if (article) article.required = true;
    holder.replaceChildren(form);
    form.querySelector("select, input").focus();
  };

  // Over the lines of a product: what they are to it.
  const named = () => ({ production: el("h2", {}, "Consumuri pentru produsul ales"), disassembly: el("h2", {}, "Încărcări (articole rezultate)") })[kind] ?? null;

  const showDetail = async () => {
    if (!current) {
      const nothing = (label) => button(label, () => {}, { disabled: true });
      // As the reference program, the print buttons of productions and vouchers stand there greyed.
      const prints = ["production", "consumption"].includes(kind) ? ["Tipărire", "Tipărire din aceeași dată", "Cumulat pe dată"].map(nothing) : [];
      return detail.replaceChildren(...[el("div", { class: "bar boxed" }, nothing("Adaug _linie"), nothing("Modific linia"), nothing("Șterg linia"), ...prints), named(),
        grid(["Cod", "Denumire articol", "UM", "Cantitate", "Preț unitar", "Valoare", "Informații suplimentare"].map((title) => ({ title, show: () => "" })), [])].filter(Boolean));
    }
    const [data, extras, chosen] = await Promise.all([book("GET", `/stock-documents/${current.id}`), book("GET", `/stock-documents/${current.id}/goods`), book("GET", `/stock-documents/${current.id}/activities`)]);
    let line = null;
    const made = extras.production;
    const locked = current.validated || Boolean(made.sale);
    const onLine = (work) => () => (line ? work(line) : say("Selectați o linie", true));
    const lots = data.lines.some((l) => extras.choices[l.id]);
    const salePriced = kind === "count" && warehouse(current.warehouse)?.at_sale_price;
    const difference = (r) => (r.book === null ? "" : (Number(r.quantity) - Number(r.book)).toFixed(3));
    // A production names the kind and the warehouse of a component before the component.
    const place = [
      ...(["count", "disassembly", "production"].includes(kind) ? [text("Tip", "kind_name")] : []),
      ...(spec.place ? [{ title: spec.place, show: (r) => warehouseName(r.warehouse ?? current.warehouse) }] : []),
    ];
    const lines = grid([
      ...(kind === "production" ? place : []),
      text("Cod", "code"), text("Denumire articol", "name"), text("UM", "unit"),
      ...(kind === "count" ? [{ title: "Cod bare", show: (r) => item(r.item)?.barcode ?? "" }] : []),
      ...(kind === "production" ? [] : place),
      ...(made.long ? [{ title: "Data", show: (r) => roDate(made.days[r.id]?.[0] ?? current.date) }, { title: "Consum validat", show: (r) => (made.days[r.id]?.[1] ? "da" : "") }] : []),
      ...(lots ? [{ title: "Lot / intrare", show: (r) => chosenText(extras.choices[r.id]) }] : []),
      ...(kind === "count" ? [quantityOf("Stoc scriptic", "book")] : []),
      ...(kind === "adjustment" ? [] : [quantityOf(spec.quantity ?? "Cantitate", "quantity")]),
      ...(kind === "count" ? [{ title: "Diferență", num: true, show: difference }, { title: "Preț", num: true, show: (r) => price(Number(r.price) ? r.price : r.listed) }] : []),
      ...(salePriced ? [{ title: "Preț vânzare", num: true, show: (r) => price(r.sale_price) }] : []),
      ...(["adjustment", "count"].includes(kind) ? [] : [decimal("Preț unitar", "price", ["use", "scrap"].includes(kind) ? 4 : 2)]),
      summed(kind === "count" ? "Val. diferență" : "Valoare", "value"),
      // Empty while the article stays what it was, as in the reference program.
      ...(spec.target ? [{ title: "Cod destinație", show: (r) => (r.target ? itemCode(r.target) : "") }, { title: "Denumire articol destinație", show: (r) => (r.target ? itemName(r.target) : "") }] : []),
      ...(spec.target && state.expanded ? [{ title: "Preț nou", num: true, show: (r) => price(extras.transfer_prices[r.id]?.[0]) }, { title: "Valoare nouă", num: true, show: (r) => (extras.transfer_prices[r.id] ? money(extras.transfer_prices[r.id][1]) : "") }] : []),
      ...(kind === "special" ? [text("Cont corespondent", "account")] : []),
      text("Informații suplimentare", "notes"),
      ...ifAny(activities, () => ({ title: "Activitate", show: (r) => nameOf(activities, chosen[r.id]) })),
      ...ifAny(projects, () => ({ title: "Proiect", show: (r) => nameOf(projects, extras.projects[r.id]) }))], data.lines, { remember: (l) => { line = l; }, total: data.lines });

    const lotOf = async (line_, incoming) => {
      if (!(await chooseLot({ id: current.id, stock: true, incoming, ...line_ }))) return;
      await reload();
      say("Alegerea a fost salvată");
    };
    const lotButton = () => button("Lot", onLine((l) => {
      const incoming = ["disassembly", "count"].includes(kind) || (kind === "special" && Number(l.quantity) > 0) || (kind === "production" && Number(l.quantity) < 0);
      return lotOf({ line: l.id, item: l.item, name: l.name, chosen: extras.choices[l.id] }, incoming);
    }), { disabled: locked });
    // A production brings its product in, a disassembly takes it out of its lots.
    const productLot = () => button("Lot produs", () => lotOf({ line: 0, item: current.item, name: itemName(current.item), chosen: extras.product }, kind === "production"), { disabled: locked });

    const costs = made.costs.length
      ? [el("h2", {}, "Alte cheltuieli (manoperă, amortizare etc.)"), grid([date("Data", "date"), text("Denumire", "name"), summed("Valoare", "value"), flag("Validat", "validated"),
        { title: "", show: (c) => button("Șterg cheltuiala", async () => { await book("DELETE", `/stock-documents/${current.id}/production-costs/${c.id}`); await reload(); }, { disabled: locked || c.validated }) }], made.costs, { total: made.costs })]
      : [];
    detail.replaceChildren(...[
      made.sale ? el("p", { class: "note" }, `Bon generat la validarea ieșirii ${made.sale}.`) : null,
      // A draft has no cost in the list, so what the article taken apart costs is said here.
      kind === "disassembly" && Number(data.document.quantity)
        ? el("p", { class: "note" }, `Preț de descărcare: ${price((Number(data.document.value) / Number(data.document.quantity)).toFixed(4))} | Valoare: ${money(data.document.value)}`)
        : null,
      el("div", { class: "bar boxed" },
        button("Adaug _linie", () => editLine(null, extras), { disabled: locked }),
        button("Modific linia", onLine((l) => editLine(l, extras)), { disabled: locked }),
        button("Șterg linia", onLine(async (l) => {
          if (!(await ask(`Ștergeți linia ${l.name}?`))) return;
          await book("DELETE", `/stock-documents/${current.id}/lines/${l.id}`);
          await reload();
        }), { disabled: locked }),
        ...(spec.fill ? [button(spec.fill, async () => {
          const added = await book("POST", `/stock-documents/${current.id}/fill`, {});
          await reload();
          say(added ? `Linii adăugate: ${added}` : "Nu este nimic de adăugat");
          if (kind === "production") await offerAlternatives(current.id, reload);
        }, { disabled: locked })] : []),
        ...(spec.target ? [button(state.expanded ? "Restrânge" : "Extindere (preț nou)", async () => { state.expanded = !state.expanded; await reload(); })] : []),
        ...(choosesStock() && kind !== "adjustment" ? [lotButton()] : []),
        ...((app.options.lot_tracking ? ["production", "disassembly"] : choosesStock() ? ["disassembly"] : []).includes(kind) && current.item ? [productLot()] : []),
        ...(projects.length ? [button("Proiect", onLine((l) => chooseProject(holder, { path: `/stock-documents/${current.id}/lines/${l.id}/project`, projects, chosen: extras.projects[l.id], name: l.name, done: reload })))] : []),
        ...(made.long && !current.validated ? [
          button("Validez consumurile", async () => {
            if (!(await chooseBefore(current.id, true))) return;
            const report = await book("POST", `/stock-documents/${current.id}/consumption-validation`, {});
            await reload();
            say(report.warnings.length ? report.warnings.join("\n") : "Consumurile au fost validate");
          }),
          button("Devalidez consumurile", async () => {
            await book("DELETE", `/stock-documents/${current.id}/consumption-validation`);
            await reload();
          })] : []),
        ...(kind === "count" ? [differences(data.lines)] : [])),
      el("div", { class: "bar boxed" }, ...(await lineTools({
        current, kind, holder, reload, items, usable, warehouses, rows, lines: data.lines, line: () => line,
        select: (l) => lines.search(l.name), longCycle: made.long,
      }))),
      named(), lines, ...costs].filter(Boolean));
  };

  const selected = (work) => () => (current ? work(current) : say("Selectați un document", true));
  // One document for each warehouse, so nothing has to be chosen but the day.
  const adjustAll = () => {
    const form = el("form", { class: "form" }, field("Data", "date", newDate(), { type: "date", required: true }));
    form.append(el("div", { class: "bar" }, save(async () => {
      const made = await book("POST", "/stock-adjustments", { date: values(form).date });
      await reload();
      say(made.lines ? `Documente: ${made.documents}, linii: ${made.lines}. Verificați-le și validați-le.` : "Nu este nimic de reglat");
    }), cancel()));
    holder.replaceChildren(form);
    form.querySelector("input").focus();
  };
  const buttons = {
    add: button("_Adaug", () => editHeader(null)),
    change: button("_Modific", selected(editHeader)),
    remove: button("_Șterg", selected(async (d) => {
      if (!(await ask(`Ștergeți documentul ${d.number}?`))) return;
      await book("DELETE", `/stock-documents/${d.id}`);
      await reload();
    })),
    validate: button("_Validez", selected(async (d) => {
      if (!(await chooseBefore(d.id, true))) return;
      let report;
      try {
        report = await book("POST", `/stock-documents/${d.id}/validation`, {});
      } catch (error) {
        if (error !== refused || kind !== "production") throw error;
        return dropShort(d.id, reload);
      }
      await reload();
      say(report.warnings.length ? report.warnings.join("\n") : "Validat");
    })),
    undo: button("_Devalidez", selected(async (d) => {
      await book("POST", `/stock-documents/${d.id}/devalidation`, {});
      await reload();
    })),
    note: button("N._C.", selected(async (d) => {
      const entries = await book("GET", `/stock-documents/${d.id}/entries`);
      holder.replaceChildren(el("h2", {}, "Nota contabilă (se înregistrează la închiderea lunii)"), entryGrid(entries));
    })),
    ...(kind === "adjustment" ? { all: button("Reglare automată la toate articolele", () => adjustAll(),
      { title: "Cere o dată și face câte o reglare nevalidată pentru fiecare gestiune, cu articolele care au valoare fără cantitate la acea dată" }) } : {}),
    ...(kind === "production" ? { products: button("Import produse", () => importProducts(holder, warehouses)) } : {}),
    ...(kind === "transfer" ? { etransport: button("e-Transport", selected(async (d) => {
      app.transportId = (await book("POST", `/transports/from-transfer/${d.id}`, {})).id;
      await open("etransport");
    })) } : {}),
  };
  const update = () => {
    const validated = Boolean(current?.validated);
    buttons.change.disabled = buttons.remove.disabled = validated;
    buttons.undo.disabled = !validated;
    buttons.validate.disabled = validated;
  };

  const table = grid([
    lockColumn,
    text("Nr. doc.", "number"), date("Data", "date"),
    ...(planned ? [{ title: "Comandă", show: planned.numberOf }] : []),
    { title: spec.warehouse ?? "Gestiune", show: (d) => warehouseName(d.warehouse) },
    ...(spec.target ? [{ title: "Gestiune primitoare", show: (d) => warehouseName(d.target) }] : []),
    ...(["use", "scrap"].includes(kind) ? [{ title: "Salariat", show: (d) => people.find((p) => p.id === d.employee)?.name ?? "" }] : []),
    ...(spec.product === undefined ? [] : [{ title: "Cod", show: (d) => itemCode(d.item) }, { title: "Denumire", show: (d) => itemName(d.item) },
      { title: "UM", show: (d) => items.find((i) => i.id === d.item)?.unit ?? "" }, quantityOf("Cantitate", "quantity")]),
    ...(spec.product ? [decimal(spec.product, "price", 2)] : []),
    ...(kind === "disassembly" ? [{ title: "Preț", num: true, show: (d) => (Number(d.quantity) ? price((Number(d.value) / Number(d.quantity)).toFixed(4)) : "") }] : []),
    // The explanation stands before the value, except after the figures of a product.
    ...(spec.product === undefined ? [text("Explicație", "notes")] : []),
    // As the reference program, a product that cost more than its preset price stands out.
    ...(kind === "count" ? ["plus", "minus"].map((key) => zeros(key === "plus" ? "Plusuri" : "Minusuri", (d) => d.found[key], (rows) => total(rows.map((d) => d.found), key))) : []),
    kind === "production" ? { ...summed("Valoare", "value"), show: (d) => el("span", { class: Number(d.lines_value) > Number(d.value) ? "bad" : "" }, money(d.value)) } : summed(kind === "count" ? "Total diferențe" : "Valoare", "value"),
    ...(kind === "count" ? [{ title: "Tip inventar", show: (d) => countTypes.find(([code]) => code === (d.found.count_type ?? ""))[1] }] : []),
    ...(spec.lines ? [summed(spec.lines, "lines_value")] : []),
    ...(spec.product === undefined ? [] : [text("Explicație", "notes"),
      ...ifAny(activities, () => ({ title: "Activitate", show: (d) => nameOf(activities, items.find((i) => i.id === d.item)?.activity) }))]),
    { ...flag("Validat", "validated"), class: "more" }], rows, {
    total: rows,
    selected: (d) => d.id === current?.id,
    onselect: async (d) => {
      if (current?.id === d.id) return;
      current = d;
      state.id = d.id;
      holder.replaceChildren();
      update();
      await showDetail();
    },
  });

  update();
  await showDetail();
  show(root, spec.title, ...tabs, period(reload),
    el("div", { class: "bar" }, ...Object.values(buttons), quickSearch(() => table)),
    effects[kind] ? el("p", { class: "note" }, effects[kind]) : null,
    holder, planned ? planned.beside(table) : table, detail);
}

/** Giving objects in use and scrapping them are two pages of one screen. */
function inventoryObjects(root) {
  const tabs = el("div", { class: "bar" }, ...[["use", "Dare în folosință"], ["scrap", "Casare"]].map(([kind, label]) =>
    button(label, async () => {
      app.objectTab = kind;
      await open("objectUse");
    }, { "aria-pressed": String(kind === app.objectTab) })));
  return stockDocuments(root, app.objectTab, [tabs]);
}

const effects = {
  special: "O operație specială adaugă în stoc sau scoate din stoc fără factură: pe fiecare linie alegeți Încărcare sau Descărcare și contul corespondent. Are efect după validare.",
  adjustment: "O reglare scade din valoarea stocului fără să schimbe cantitatea, de regulă valoarea rămasă la un articol cu cantitate zero. Are efect după validare.",
};

const documentScreens = { transfers: "transfer", consumption: "consumption", production: "production",
  stocktaking: "count", disassembly: "disassembly", specialOperations: "special", adjustments: "adjustment" };

/** Goes to the screen where a document was typed, with it selected. */
export async function openOperation(screen, id, day, explanation = "") {
  if (day < app.from || day > app.to) {
    const [y, m] = day.split("-").map(Number);
    app.from = `${day.slice(0, 7)}-01`;
    app.to = iso(new Date(y, m, 0));
  }
  const direction = { purchases: "in", sales: "out" }[screen];
  if (direction) app.documents[direction].id = id;
  if (screen === "objectUse") app.objectTab = explanation.startsWith("Casare") ? "scrap" : "use";
  if (screen === "openingStock") app.openingDocument = id;
  const kind = screen === "objectUse" ? app.objectTab : screen === "priceChanges" ? "price" : documentScreens[screen];
  if (kind) (app.stock[kind] ??= {}).id = id;
  await open(screen);
}

async function itemCard(root) {
  const [items, warehouses, activities] = await Promise.all(["/items", "/warehouses", "/groups/activities"].map((path) => book("GET", path)));
  const span = spanOf(root);
  const state = app.card;
  state.item ??= items[0]?.id;
  const wanted = (id) => ({ item: id, from: span.from, to: span.to, ...(state.warehouse && { warehouse: state.warehouse }), ...(state.activity && { activity: state.activity }), ...(state.lot && { lot: state.lot }) });
  const card = state.item
    ? await book("GET", `/stock/card${query(wanted(state.item))}`)
    : { initial: "0.000", initial_value: "0.00", left: "0.000", left_value: "0.00", price: "0.0000", lines: [], remaining: [] };
  let chosen = null;
  const below = el("div");
  const table = grid([date("Data", "date"), text("Nr. doc.", "number"), text("Explicație", "explanation"), text("Gestiune", "warehouse"),
    ...(app.options.lot_tracking ? [text("Lot", "lot")] : []),
    moved("Cantitate intrată", "received"), moved("Cantitate ieșită", "issued"),
    { title: "Preț unitar", num: true, show: (r) => money(Number(r.price).toFixed(4)), sort: (r) => Number(r.price) },
    amount("Valoare intrată", (r) => r.received_value, (rows) => total(rows, "received_value")), amount("Valoare ieșită", (r) => r.issued_value, (rows) => total(rows, "issued_value")),
    ...(state.running ? [quantityOf("Stoc", "left"), amount("Sold", (r) => r.left_value)] : []),
    ...ifAny(activities, () => text("Activitate", "activity"))], card.lines, { total: card.lines, remember: (r) => { chosen = r; } });
  const parts = (title, rows, note = "") => below.replaceChildren(el("h2", {}, title), ...(note ? [el("p", { class: "note" }, note)] : []), grid([
    { title: "Data", show: (p) => (p.date ? roDate(p.date) : "") }, text("Nr. doc.", "number"),
    ...(app.options.lot_tracking ? [text("Lot", "lot")] : []),
    quantityOf("Cantitate", "quantity"), decimal("Preț unitar", "price", 4), summed("Valoare", "value"),
    { title: "Explicație", show: (p) => `${p.source} ${p.partner}`.trim() }], rows, { total: rows }));
  // An issue shows the receipts it was taken from, a receipt the issues that took from it.
  const discharges = (r) => {
    if (r.sources.length) {
      // The average cost mixes the receipts: the pieces are known, but they cost something else.
      const mixed = r.sources.reduce((all, p) => all + Math.round(Number(p.value) * 100), 0) !== Math.round(Number(r.issued_value) * 100);
      return parts("Intrări descărcate de ieșirea curentă", r.sources, mixed ? `Prețurile sunt cele de intrare. Ieșirea a costat ${money(r.issued_value)}, după metoda de descărcare.` : "");
    }
    if (r.uses.length) return parts("Ieșiri descărcate la zi din intrarea curentă", r.uses);
    return say("Nu există descărcări legate de această linie", true);
  };
  const place = state.warehouse ? nameOf(warehouses, Number(state.warehouse)) : "";
  const line = (work) => () => (chosen ? work(chosen) : say("Selectați o linie", true));
  show(root, "Fișe articole",
    periodOf(root, (v) => { state.item = Number(v.item); state.warehouse = v.warehouse; state.running = v.running; state.activity = v.activity; state.lot = v.lot; return itemCard(root); },
      optional(["warehouse", "Gestiune"], named(warehouses), state.warehouse),
      choice("Articol", "item", named(items), String(state.item ?? "")),
      ...ifAny(activities, () => optional(["activity", "Activitate"], named(activities), state.activity)),
      ...(app.options.lot_tracking ? [field("Lot", "lot", state.lot ?? "")] : []),
      check("Stoc și sold după fiecare operațiune", "running", state.running),
      button("_Tipărire", () => (state.item ? printCard(items.find((i) => i.id === state.item), place, card, span) : say("Alegeți un articol", true))), quickSearch(() => table)),
    el("div", { class: "bar" },
      button("Deschide operația", line((r) => openOperation(r.screen, r.document, r.date, r.explanation))),
      button("Componența stocului final", () => parts("Componența stocului final", card.remaining)),
      button("Descărcări", line(discharges)),
      button("Tipărire toate fișele", () => printCards(items, wanted, place, span))),
    el("div", { class: "above" }, boxes(["Stoc inițial", short(card.initial, 3)], ["Sold inițial", money(card.initial_value)])),
    table,
    el("div", { class: "above" }, boxes(["Stoc final perioadă", short(card.left, 3)], ["Sold final perioadă", money(card.left_value)], ["Preț mediu stoc", money(card.price)])),
    below);
}

async function stockStatus(root) {
  const [warehouses, types, items, suppliers, groups] = await Promise.all(["/warehouses", "/item-types", "/items", "/suppliers", "/groups/items"].map((path) => book("GET", path)));
  const span = spanOf(root);
  const state = app.status;
  if (!app.options.lot_tracking) state.by_lot = false;
  const rows = await book("GET", `/stock/status${query({ from: span.from, to: span.to, ...Object.fromEntries(Object.entries(state).filter(([key, v]) => v && !["hide", "age", "unit", "lot", "vat"].includes(key))) })}`);
  if (!state.by_lot || !rows.some((r) => r.lot === state.lot)) state.lot = "";
  const shown = visible(rows, state, span, items).filter((r) => !state.lot || r.lot === state.lot);
  const tools = statusTools({ rows: shown, items, types, span });
  const table = grid([text("Gestiune", "warehouse"), text("Denumire articol", "name"), text("Cod", "code"), text("UM", "unit"), text("Tip", "item_type"),
    ...(state.by_date ? [{ title: "Data intrării", show: (r) => (r.date ? roDate(r.date) : ""), sort: (r) => r.date ?? "" }] : []),
    ...(state.by_lot ? [text("Lot", "lot"), { title: "Valabilitate", show: (r) => (r.expiry ? roDate(r.expiry) : ""), sort: (r) => r.expiry ?? "" }] : []),
    // By the date of entry each row is what lies of one receipt: nothing moves in it.
    ...(state.by_date ? [] : [quantityOf("Stoc inițial", "initial"), quantityOf("Cant. intrată", "received"), quantityOf("Cant. ieșită", "issued")]), quantityOf("Stoc final", "left"),
    quantityOf("Comenzi intrări", "ordered_in"), quantityOf("Comenzi ieșiri", "ordered_out"), quantityOf("Disponibil", "available"), decimal("Preț mediu", "price", 2),
    ...(state.by_date ? [] : [summed("Sold inițial", "initial_value"), summed("Valoare intrări", "received_value"), summed("Valoare ieșiri", "issued_value")]), summed("Sold final", "left_value")], shown,
  { onselect: tools.select, rowClass: tools.rowClass });
  const filters = [["warehouse", "Gestiune", named(warehouses)], ["supplier", "Furnizor", named(suppliers)], ["item_type", "Tip", types.map((t) => [t.code, t.name])], ["item", "Articol", named(items)],
    ["group", "Grupa", named(groups)],
    ["unit", "UM", [...new Set(items.map((i) => i.unit.toUpperCase()).filter(Boolean))].sort().map((u) => [u, u])],
    ["vat", "Cota TVA", [...new Set(items.map((i) => Number(i.vat)))].sort((a, b) => a - b).map((v) => [String(v), `${v}%`])],
    ...(state.by_lot ? [["lot", "Lot", [...new Set(rows.map((r) => r.lot).filter(Boolean))].sort().map((l) => [l, l])]] : [])];
  const checks = [["by_date", "După data intrării"], ["below_min", "Articole sub stoc minim"], ["sale_price", "La preț de vânzare"], ...(app.options.lot_tracking ? [["by_lot", "Pe loturi"]] : [])];
  const shops = stockExport(warehouses.filter((w) => w.kind === "quantity"));
  show(root, "Situație stocuri",
    periodOf(root, (v) => {
      for (const [name] of filters) state[name] = v[name];
      for (const [name] of checks) state[name] = v[name];
      return stockStatus(root);
    },
      ...filters.map(([name, label, options]) => optional([name, label], options, state[name])),
      ...checks.map(([name, label]) => check(label, name, state[name])), ...tools.checks,
      button("_Tipărire", tools.print), quickSearch(() => table), shops.button),
    tools.bar, shops.holder, table,
    el("div", { class: "sums" }, boxes(...[["Sold inițial", "initial_value"], ["Valoare intrări", "received_value"], ["Valoare ieșiri", "issued_value"], ["Sold final", "left_value"]].map(([name, key]) => [name, money(total(shown, key))]))));
}

async function management(root) {
  const span = spanOf(root);
  const warehouses = await book("GET", "/warehouses");
  if (app.managed !== "all") app.managed = warehouses.some((w) => w.id === app.managed) ? app.managed : warehouses[0]?.id;
  const report = app.managed
    ? await book("GET", `/stock/management${query({ from: span.from, to: span.to, ...(app.managed !== "all" && { warehouse: app.managed }) })}`)
    : { opening: "0.00", received: "0.00", issued: "0.00", closing: "0.00", lines: [], warnings: [] };
  let chosen = null;
  const table = grid([date("Data", "date"), text("Explicație", "explanation"), text("Număr intern", "number"),
    summed("Intrări", "received"), summed("Ieșiri", "issued")], report.lines, { total: report.lines, remember: (r) => { chosen = r; } });
  const document = () => {
    if (!chosen) return say("Selectați o linie", true);
    if (!chosen.screen) return say("Linia este o notă contabilă fără document", true);
    return openOperation(chosen.screen, chosen.document, chosen.date);
  };
  const name = app.managed === "all" ? "Toate gestiunile" : nameOf(warehouses, app.managed);
  show(root, "Raport de gestiune",
    periodOf(root, (v) => { app.managed = v.warehouse === "all" ? "all" : Number(v.warehouse); return management(root); },
      choice("Gestiune", "warehouse", [...named(warehouses), ["all", "Toate gestiunile"]], String(app.managed ?? "")),
      button("_Tipărire", () => managementPrints(report, name, span, false)),
      button("Tipărire pe zile", () => managementPrints(report, name, span, true)), button("Vizualizare document", document), quickSearch(() => table)),
    el("div", { class: "above" }, boxes(["Sold inițial", money(report.opening)])),
    report.warnings.length ? el("ul", { class: "checks" }, ...report.warnings.map((w) => el("li", { class: "bad" }, w))) : null,
    table,
    el("div", { class: "above" }, boxes(["Total intrări", money(report.received)], ["Total ieșiri", money(report.issued)], ["Sold final", money(report.closing)])));
}

async function commercial(root, name, title) {
  const span = spanOf(root);
  const all = await book("GET", `/stock/reports/${name}${query({ from: span.from, to: span.to })}`);
  const trade = name === "purchases" || name === "sales";
  const tools = reportTools(root, all, name, title);
  const rows = tools.rows;
  // The entries of inventory objects have their own columns.
  const entries = name === "objects" && tools.situation === "Intrări";
  const table = grid([date("Data", "date"), text(name === "objects" || name === "consumption" ? "Document" : "Nr. doc.", "number"), ...(entries ? [] : [text("Tip", name === "objects" ? "kind" : "item_type")]),
    text("Denumire articol", "name"), text("Cod", "code"), ...(entries ? [] : [text("UM", "unit")]), text("Gestiune", "warehouse"), ...(trade ? [text(name === "sales" ? "Client" : "Furnizor", "partner")] : []),
    ...(app.options.lot_tracking ? [text("Lot", "lot")] : []),
    ...(trade && all.some((r) => r.activity) ? [text("Activitate", "activity")] : []),
    quantityOf("Cantitate", "quantity"), decimal("Preț unitar", "price", 2), summed("Valoare", "value"),
    ...(entries ? [["În folosință", "used_on"], ["Casat", "scrapped_on"]].map(([title, key]) => ({ title, show: (r) => (r[key] ? roDate(r[key]) : ""), sort: (r) => r[key] ?? "" })) : []),
    ...(name === "sales" ? [{ ...summed("Adaos", "markup"), show: (r) => money(r.markup ?? "0.00"), total: (all) => money(total(all.filter((r) => r.markup !== null), "markup")) },
      { title: "%", num: true, show: (r) => r.percent ?? "0.00", sort: (r) => Number(r.percent) }] : [])], rows,
  { total: rows, onselect: tools.select, rowClass: (r) => (!r.validated ? "draft" : r.kind === "Consum producție" ? "detail" : "") });
  show(root, title, tools.period(button("_Tipărire", () => (tools.print ? tools.print() : print())), quickSearch(() => table)), tools.bar, table);
}

export const stock = {
  ...Object.fromEntries(Object.entries(documentScreens).map(([screen, kind]) => [screen, (root) => stockDocuments(root, kind)])),
  objectUse: inventoryObjects,
  openingStock,
  priceChanges,
  itemCard,
  stockStatus,
  management,
  purchasesReport: (root) => commercial(root, "purchases", "Situație aprovizionări"),
  salesReport: (root) => commercial(root, "sales", "Situație vânzări"),
  consumptionReport: (root) => commercial(root, "consumption", "Situație consumuri"),
  objectsReport: (root) => commercial(root, "objects", "Situație obiecte inventar"),
  productionReport: (root) => productionReport(root),
};
