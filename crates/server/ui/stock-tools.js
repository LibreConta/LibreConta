// Printing, quick selection, barcodes, serials, activities and the other tools of the stock
// screens, and the filters and print choices of the stock reports.
import { cumulated, deliveryNote, docHead, documentContent, lineImportTools, loadDocument, printPages, producedDay, receptionNote, stocktakingDecision, warrantyForm } from "./goods.js";
import { panel, printSheet, small, sum, table, tickBox } from "./panel.js";
import { serialWindow } from "./serials.js";
import { openOperation } from "./stock.js";
import { periodOf, pick, spanOf } from "./report.js";
import { icon } from "./icons.js";
import { evaluate } from "./trade-tools.js";
import { app, ask, book, button, check, choice, el, field, guarded, idOrNull, iso, lookup, money, noteNames, open, query, roDate, say, short, today, newDate } from "./ui.js";

/** Tools of the document that is open. */
/** What a count found, at the end of the line of its lines' buttons. */
export function differences(lines) {
  const plus = sum(lines.filter((l) => Number(l.value) > 0), (l) => l.value);
  const minus = sum(lines.filter((l) => Number(l.value) < 0), (l) => -l.value);
  return el("p", { class: "note differences" }, `Plusuri: ${money(plus)} | Minusuri: ${money(minus)} | Total diferențe: ${money((plus - minus).toFixed(2))}`);
}

export async function lineTools(ctx) {
  const { current, kind, holder, reload, items, warehouses } = ctx;
  const locked = current.validated;
  const context = { items, warehouses };
  const activities = await book("GET", "/groups/activities");
  const need = (work) => () => (ctx.line() ? work(ctx.line()) : say("Selectați o linie", true));
  const add = (item, quantity) => book("POST", `/stock-documents/${current.id}/lines`, { item, quantity, price: "0" });
  const sameDay = () => Promise.all(ctx.rows.filter((d) => d.date === current.date).map((d) => loadDocument(d.id)));
  // Documents with the same number and date are one, printed together.
  const together = () => Promise.all(ctx.rows.filter((d) => d.date === current.date && d.number === current.number).map((d) => loadDocument(d.id)));
  // Typed, the title and the two signatures replace those of the paper, as in the reference program.
  const own = el("details", { class: "titles" }, el("summary", {}, "Titlu și semnături la tipărire"),
    field("Titlu", "print_title", ""), field("Prima semnătură", "print_first", ""), field("A doua semnătură", "print_second", ""));
  const typed = (options) => {
    const [title, first, second] = [...own.querySelectorAll("input")].map((i) => i.value.trim());
    return { ...options, ...(title && { title }), ...((first || second) && { roles: [first, second].filter(Boolean).map((role) => [role]) }) };
  };
  const print_ = (options = {}, documents = together) => async () => printPages((await documents()).map((d) => documentContent(d, context, typed(options))));
  const daily = (title, options) => async () => printPages([cumulated(await sameDay(), context, title, options)]);

  const quick = async () => {
    // A scrapping takes from what is in use, not from a warehouse.
    const scrap = kind === "scrap";
    const [levels, types] = await Promise.all([scrap ? "/stock/current?in_use=true" : "/stock/current", "/item-types"].map((path) => book("GET", path)));
    const warehouse = current.warehouse;
    const of = (id, key) => levels.filter((l) => l.item === id && (scrap || l.warehouse === warehouse)).reduce((s, l) => s + Number(l[key]), 0);
    const held = (id) => of(id, "quantity");
    const offered = ctx.usable.filter((i) => kind === "count" || held(i.id) > 0);
    if (!offered.length) return say("Nu există articole în stoc", true);
    const inputs = offered.map((i) => small(`Cantitate ${i.name}`, ""));
    // A tick takes the whole stock of the article, as in the reference program.
    const whole = offered.map((i, at) => tickBox(`Preluat ${i.name}`, false, (e) => { inputs[at].value = e.target.checked ? short(held(i.id).toFixed(3)) : ""; }));
    const list = table(["Cod", "Denumire", "Tip", "UM", "Stoc", "Valoare", "Cantitate", "Preluat"],
      offered.map((i, at) => [i.code, i.name, types.find((t) => t.code === i.item_type)?.name, i.unit, short(held(i.id).toFixed(3)), money(of(i.id, "value").toFixed(2)), inputs[at], whole[at]]));
    const search = field("Căutare", "search", "", { type: "search", oninput: (e) => {
      const wanted = e.target.value.trim().toLocaleLowerCase("ro");
      list.querySelectorAll("tbody tr").forEach((tr, at) => { tr.hidden = !`${offered[at].code} ${offered[at].name}`.toLocaleLowerCase("ro").includes(wanted); });
    } });
    const worth = offered.reduce((s, i) => s + of(i.id, "value"), 0).toFixed(2);
    const all = button("Bifez tot", () => whole.forEach((box) => {
      box.checked = true;
      box.dispatchEvent(new Event("change"));
    }));
    panel(holder, "Selecție rapidă", [search, all, el("div", { class: "wide" }, list), el("p", { class: "note wide" }, `Valoarea stocului: ${money(worth)}`)], async () => {
      for (const [at, i] of offered.entries()) if (inputs[at].value.trim()) await add(i.id, evaluate(inputs[at].value.trim()));
      await reload();
    }, "Accept");
  };

  const serials = need(async (line) => {
    const [saved, free] = await Promise.all([book("GET", `/stock-documents/${current.id}/serials`), book("GET", `/available-serials${query({ item: line.item })}`)]);
    serialWindow(holder, { name: line.name, code: line.code, saved: saved[line.id] ?? [], free, path: `/stock-documents/${current.id}/lines/${line.id}/serials` });
  });
  const productSerials = async () => {
    const path = `/stock-documents/${current.id}/product-serials`;
    const product = items.find((i) => i.id === current.item);
    serialWindow(holder, { name: product?.name ?? "", code: product?.code, saved: await book("GET", path), path });
  };

  const activity = need(async (line) => {
    const chosen = await book("GET", `/stock-documents/${current.id}/activities`);
    panel(holder, `Activitate ${line.name}`, [lookup("Activitate", "activity", activities, chosen[line.id])], async (v) => {
      await book("PUT", `/stock-documents/${current.id}/lines/${line.id}/activity`, { activity: idOrNull(v.activity) });
      await reload();
    });
  });

  // The receipts that still hold stock, of the chosen line or of the article being typed; of
  // a validated line, the receipts that it was taken from.
  const receipts = async () => {
    const line = ctx.line();
    const id = Number(holder.querySelector('[name="item"]')?.value) || line?.item;
    const item = items.find((i) => i.id === id);
    if (!item) return say("Selectați o linie", true);
    const shown = (title, column, rows, note) => holder.replaceChildren(el("h2", {}, `${title}: ${item.name}`),
      table(["Data", "Nr.", "Fel", "Furnizor", "Preț intrare", column], rows), note ? el("p", { class: "note" }, note) : "");
    const row = (r, quantity) => [r.date ? roDate(r.date) : "", r.number, r.source, r.partner, money(short(r.price, 2)), short(quantity, 3)];
    if (locked) {
      const card = await book("GET", `/stock/card${query({ item: id, from: current.date, to: current.date })}`);
      const taken = card.lines.filter((l) => l.document === current.id && !["purchases", "sales", "purchasesFx", "salesFx"].includes(l.screen)).flatMap((l) => l.sources);
      if (taken.length) return shown("Intrări descărcate", "Cantitate descărcată", taken.map((r) => row(r, r.quantity)));
    }
    // The stock leaves the warehouse of the line, which may be another than the document's.
    const place = Number(holder.querySelector('[name="warehouse"]')?.value) || line?.warehouse || current.warehouse;
    const rows = await book("GET", `/last-receipts${query({ item: id, open: true, ...(place && { warehouse: place }) })}`);
    const left = rows.reduce((s, r) => s + Number(r.left), 0).toFixed(3);
    shown("Ultimele intrări", "Cantitate rămasă", rows.map((r) => row(r, r.left)),
      `Total în stoc: ${short(left, 3)} ${item.unit}. Preț de vânzare fără TVA ${money(short(item.price, 2))}, cu TVA ${money(short(item.price_with_vat, 2))}.`);
  };

  const fromOrder = async () => {
    const orders = await book("GET", `/orders${query({ direction: "out", open: true })}`);
    if (!orders.length) return say("Nu există comenzi active", true);
    panel(holder, "Preia din comandă", [choice("Comandă", "order", orders.map((o) => [String(o.id), `${o.number} ${o.partner_name}`]), "")], async (v) => {
      const order = await book("GET", `/orders/${v.order}`);
      for (const c of order.consumptions) await add(c.item, c.quantity);
      await reload();
    }, "Accept");
  };

  const employee = async () => {
    const [people, chosen] = await Promise.all([book("GET", "/employee-names"), book("GET", `/stock-documents/${current.id}/employee`)]);
    panel(holder, "Salariat", [choice("Salariat", "employee", [["", ""], ...people.map((e) => [String(e.id), e.name])], String(chosen.employee ?? ""))], async (v) => {
      await book("PUT", `/stock-documents/${current.id}/employee`, { employee: idOrNull(v.employee) });
      await reload();
      say("Salvat");
    });
  };

  const barcode = field("Cod de bare", "barcode", "", {
    onkeydown: guarded(async (event) => {
      if (event.key !== "Enter") return;
      event.preventDefault();
      const code = event.target.value.trim();
      const item = items.find((i) => code && (i.barcode === code || i.code === code));
      if (!item) return say(`Niciun articol cu codul ${code}`, true);
      const found = ctx.lines.find((l) => l.item === item.id);
      event.target.value = "";
      // An article already on the document is selected, not added twice.
      if (found) return ctx.select(found);
      await add(item.id, "1");
      await reload();
    }),
  });

  const reception = async () => {
    const [documents, types] = await Promise.all([together(), book("GET", "/item-types")]);
    printPages(documents.map((d) => receptionNote(d, context, types)));
  };
  // Two copies on the page: one leaves with the goods, one stays.
  const delivery = async () => printPages((await together()).map((d) => [...deliveryNote(d, context), el("hr"), ...deliveryNote(d, context)]));

  // Nothing is printed of a document that can still change, except the counting lists.
  const together_ = (withConsumption) => async () => printPages([producedDay(await sameDay(), context, withConsumption, typed({}))]);
  const made = kind === "production";
  const printing = !locked && kind !== "count" ? [] : [
    button("Tipărire", print_()),
    button("Tipărire din aceeași dată", made ? together_(true) : print_({}, sameDay)),
    button("Cumulat pe dată", daily(`${{ production: "Predări", disassembly: "Dezmembrări", special: "Operații speciale" }[kind] ?? "Documente"} cumulate`)),
    ...(["consumption", "use", "scrap"].includes(kind) ? [button("Tipărire din interval", print_({}, () => Promise.all(ctx.rows.filter((d) => d.validated).map((d) => loadDocument(d.id)))))] : []),
    ...(kind === "transfer" ? [button("Notă de recepție", reception), button("Aviz de însoțire", delivery)] : []),
    ...(made ? [button("Doar predare", print_({ onlyProduct: true, roles: [["Gestionar"], ["Primitor"]] })),
      button("Doar consum", print_({ title: "Listă de consum", onlyLines: true, roles: [["Predător"], ["Primitor"]] })),
      button("Predări cumulate pe dată", together_(false))] : []),
    ...(kind === "disassembly" ? [button("PV de dezmembrare", print_({ onlyProduct: true }))] : []),
    ...(kind === "disassembly" ? [button("Doar încărcări", print_({ title: "Încărcări din dezmembrare", onlyLines: true, roles: [["Predător"], ["Primitor"]] })),
      button("Încărcări cumulate pe dată", daily("Încărcări din dezmembrare cumulate", { onlyLines: true }))] : []),
    ...(kind === "count" ? [button("Listă de numărare", print_({ title: "Listă de numărare", blank: true })),
      button("Decizia de inventariere", () => stocktakingDecision(holder, warehouses.find((w) => w.id === current.warehouse), current.date))] : []),
  ];
  return [
    ...(kind === "transfer" && locked ? [button("Garanție", () => warrantyForm(holder, { title: `Aviz / transfer ${current.number} din ${roDate(current.date)}`, date: current.date },
      ctx.lines.map((line) => ({ ...line, item: items.find((i) => i.id === (line.target ?? line.item)) }))))] : []),
    ...(locked ? [] : [barcode, button("Selecție rapidă", quick)]),
    ...(locked || !["consumption", "production", "use"].includes(kind) ? [] : [button("Serii", serials)]),
    ...(locked || kind !== "production" ? [] : [button("Serii produs", productSerials)]),
    ...(activities.length ? [button("Activitate", activity)] : []),
    button("Ultimele intrări", receipts),
    ...(!locked && ["consumption", "production"].includes(kind) ? [button("Preia din comandă", fromOrder)] : []),
    ...(["use", "scrap"].includes(kind) ? [button("Salariat", employee)] : []),
    ...lineImportTools(ctx),
    // The papers stand on a line of their own.
    ...(printing.length ? [el("span", { class: "print-row" }, ...printing, own)] : []),
  ];
}

/** A validated minute that gives an article the price of its sales. */
async function takePrice({ item, date, price }) {
  const head = { kind: "price", number: "", date, warehouse: null, target: null, item: null, quantity: "0", price: "0", notes: "" };
  const { id } = await book("POST", "/stock-documents", head);
  try {
    await book("POST", `/stock-documents/${id}/lines`, { item, quantity: "0", price });
    await book("POST", `/stock-documents/${id}/validation`, {});
  } catch (error) {
    // A minute that could not be validated is not left behind.
    await book("DELETE", `/stock-documents/${id}`);
    throw error;
  }
}

/** The bulk price changes, above the list of minutes. */
export function priceTools(ctx) {
  if (ctx.kind !== "price") return [];
  const places = ctx.warehouses.filter((w) => w.kind === "quantity" && w.at_sale_price);
  const chosen = () => [lookup("Gestiune", "warehouse", places, places[0]?.id), field("Data", "date", newDate(), { type: "date" })];
  // As the reference program, each price that the sales took otherwise is asked about, one at a time.
  const fromIssues = () => panel(ctx.holder, "Generare din ieșiri", chosen(), async (v) => {
    const found = await book("GET", `/goods/price-differences${query({ warehouse: Number(v.warehouse), date: v.date })}`);
    if (!found.length) return say("Ieșirile au prețurile din Articole");
    let made = 0;
    for (const d of found) {
      const answer = await ask(`La ${d.name}, data ${roDate(d.date)}: preț curent ${money(short(d.current, 2))}, preț din ieșiri ${money(short(d.price, 2))}. Doriți să schimbați prețul? (Esc oprește)`, true);
      if (answer === null) break;
      if (!answer) continue;
      await takePrice(d);
      made += 1;
    }
    await open(app.screen);
    say(`Procese verbale create și validate: ${made}`);
  });
  const byPercent = () => panel(ctx.holder, "Modificare procentuală", [...chosen(),
    field("Procent", "percent", "", { inputmode: "decimal" }),
    field("Zecimale preț", "decimals", "2", { type: "number", min: "0", max: "4" }),
  ], async (v) => {
    const made = await book("POST", "/price-change-generation", { warehouse: Number(v.warehouse), date: v.date, percent: v.percent, decimals: Number(v.decimals) });
    await open(app.screen);
    say(`Procese verbale create, nevalidate: ${made}`);
  });
  return [el("div", { class: "bar" }, button("Generare din ieșiri", fromIssues), button("Modificare procentuală", byPercent))];
}

/** Print choices of the stock status. `rows` are the rows on the screen. */
export function statusTools(ctx) {
  const { rows, items, span } = ctx;
  let chosen = null;
  const heading = (title) => docHead(title, "", "", [`Perioada ${roDate(span.from)} - ${roDate(span.to)}`]);
  const printed = (title, head, lines) => printSheet(...heading(title), table(head, lines));
  const grouped = (key) => {
    const totals = new Map();
    for (const r of rows) {
      const name = key(r);
      totals.set(name, [...(totals.get(name) ?? []), r]);
    }
    return [...totals].sort(([a], [b]) => a.localeCompare(b, "ro"));
  };
  const account = (r) => ctx.types.find((t) => t.name === r.item_type)?.account ?? "";
  const listed = (key) => () => printSheet(...heading("Situația stocurilor"), ...grouped(key).flatMap(([name, list]) => [el("h2", {}, name),
    table(["Gestiune", "Denumire", "Stoc final", "Preț mediu", "Sold final"], list.map((r) => [r.warehouse, r.name, short(r.left), money(short(r.price, 2)), money(r.left_value)])),
    el("p", {}, `Total ${name}: ${money(sum(list, (r) => r.left_value))}`)]));
  const totals = (title, key) => () => printed(title, ["Gestiune", title, "Sold final"],
    grouped((r) => `${r.warehouse}\t${key(r)}`).map(([name, list]) => [...name.split("\t"), money(sum(list, (r) => r.left_value))]));
  // The usual printout: the articles of each warehouse with its totals, and the whole total.
  const print = () => {
    const head = ["Denumire", "Cod", "UM", "Stoc inițial", "Cant. intrată", "Cant. ieșită", "Stoc final", "Sold inițial", "Valoare intrări", "Valoare ieșiri", "Sold final"];
    const amounts = ["initial_value", "received_value", "issued_value", "left_value"];
    const totals = (name, list) => [name, "", "", "", "", "", "", ...amounts.map((key) => money(sum(list, (r) => r[key])))];
    const line = (r) => [r.name, r.code, r.unit, short(r.initial), short(r.received), short(r.issued), short(r.left), ...amounts.map((key) => money(r[key]))];
    printSheet(...heading("Situația stocurilor"), ...grouped((r) => r.warehouse).flatMap(([name, list]) => [el("h2", {}, name),
      table(head, [...list.map(line), totals(`Total ${name}`, list)])]),
    table(head, [totals("Total general", rows)]));
  };
  const bar = el("div", { class: "bar" },
    button("Numai sume finale", () => printed("Sume finale", ["Gestiune", "Denumire", "Stoc final", "Preț mediu", "Sold final"],
      rows.map((r) => [r.warehouse, r.name, short(r.left), money(short(r.price, 2)), money(r.left_value)]))),
    button("Numai totaluri", () => printed("Totaluri pe gestiuni", ["Gestiune", "Sold final"],
      grouped((r) => r.warehouse).map(([name, list]) => [name, money(sum(list, (r) => r.left_value))]))),
    button("Totaluri pe tip", totals("Tip", (r) => r.item_type)),
    button("Totaluri pe cont", totals("Cont", account)),
    button("Grupat după tip", listed((r) => r.item_type)),
    button("Grupat după cont", listed(account)),
    button("Fișa articolului", async () => {
      if (!chosen) return say("Selectați un rând", true);
      app.card.item = chosen.item;
      await open("itemCard", { span });
    }));
  const checks = [check("Ascunde liniile goale", "hide", app.status.hide, { onchange: guarded(async (e) => { e.stopPropagation(); app.status.hide = e.target.checked; await open("stockStatus"); }) }),
    ...(app.status.by_date ? [field("Vechime minimă (zile)", "age", app.status.age ?? "", { type: "number", min: "0", onchange: guarded(async (e) => { e.stopPropagation(); app.status.age = e.target.value; await open("stockStatus"); }) })] : [])];
  return {
    bar, checks, print,
    select: (r) => { chosen = r; },
    // Articles below the minimum or negative stand out.
    rowClass: (r) => (Number(r.left) < 0 || Number(r.left) < Number(items.find((i) => i.id === r.item)?.min_stock ?? 0) ? "low" : ""),
  };
}

const situations = { Intrare: "Intrări", "Stoc inițial": "Intrări", "Dare în folosință": "Date în folosință", Casare: "Casate" };
const documentKinds = { "": "Factură", B: "Bon de casă", A: "Aviz", C: "Bon cu cod fiscal", f: "Factură cu bon fiscal", T: "Taxare inversă", e: "Exceptate AMEF" };

/** What the first entry of a list says. */
const everything = { situation: "Toate stările", kind: "Toate documentele", supplier: "Toți furnizorii", agent: "Toți agenții", warehouse: "Toate gestiunile", item_type: "Toate tipurile", name: "Toate articolele",
  validated: "Validate și nevalidate", group: "Toate grupele", unit: "Toate", account: "Toate conturile", employee: "Toți salariații", operation: "Toate operațiile", activity: "Toate activitățile", project: "Toate proiectele", lot: "Toate loturile", order: "Toate comenzile" };

/** The choices of `Operație` of the inventory objects, as the reference program has them. An entry knows its
 * pieces in use and scrapped; a voucher is one of the two. */
const objectChoices = {
  "Numai în folosință": (r) => (r.in_use === null ? r.kind === "Dare în folosință" : Number(r.in_use) > 0),
  "Nedate în folosință": (r) => r.in_use !== null && Number(r.quantity) > Number(r.in_use) + Number(r.scrapped),
  "Numai casate": (r) => (r.scrapped === null ? r.kind === "Casare" : Number(r.scrapped) > 0),
  "Necasate": (r) => (r.scrapped === null ? r.kind !== "Casare" : Number(r.scrapped) < Number(r.quantity)),
};

/** The filters and prints of the purchase, sales, consumption, objects and production reports. */
export function reportTools(root, all, name, title) {
  const span = spanOf(root);
  const state = ((app.reports ??= {})[name] ??= name === "objects" ? { situation: "Intrări" } : {});
  const trade = name === "purchases" || name === "sales";
  const partner = name === "sales" ? "Client" : "Furnizor";
  const read = {
    situation: (r) => situations[r.kind] ?? r.kind, kind: (r) => (trade ? documentKinds[r.kind] ?? r.kind : r.kind),
    warehouse: (r) => r.warehouse, partner: (r) => r.partner, supplier: (r) => r.supplier, name: (r) => r.name, code: (r) => r.code,
    item_type: (r) => r.item_type, group: (r) => r.group, unit: (r) => r.unit, account: (r) => r.account, employee: (r) => r.employee,
    validated: (r) => (r.validated ? "Validate" : "Nevalidate"), activity: (r) => r.activity, project: (r) => r.project, lot: (r) => r.lot, agent: (r) => r.agent, order: (r) => r.order,
  };
  // A supplier filter of sales matches any of the suppliers the pieces came from.
  const matches = (key, r, value) => (key === "operation" ? objectChoices[value](r)
    : key === "supplier" ? r.supplier.split(", ").includes(value) : read[key](r) === value);
  // The lists of each screen in the order of the reference program, then those that show only with their data.
  const article = [["item_type", "Tip articol"], ["name", "Articol"], ["validated", "Stare"]];
  const own = {
    purchases: [["kind", "Tip document"], ["partner", partner], ["agent", "Agent"], ["warehouse", "Gestiune"], ...article, ["group", "Grupa"], ["unit", "UM"], ["account", "Cont"]],
    sales: [["kind", "Tip document"], ["partner", partner], ["supplier", "Furnizor"], ["agent", "Agent"], ["warehouse", "Gestiune"], ...article, ["group", "Grupa"], ["unit", "UM"], ["account", "Cont"]],
    consumption: [["warehouse", "Gestiune"], ["group", "Grupa"], ["kind", "Tip document"], ...article],
    objects: [["situation", "Stare obiect"], ["warehouse", "Gestiune"], ["employee", "Salariat"], ["group", "Grupa"], ["operation", "Operație"], ...article.slice(1), ["item_type", "Tip articol"]],
    production: [["warehouse", "Gestiune"], ["order", "Comandă"], ["group", "Grupa"], ["name", "Articol"], ["validated", "Stare"], ["item_type", "Tip articol"]],
  };
  const filters = [...own[name], ["activity", "Activitate"], ["project", "Proiect"], ["lot", "Lot"]];
  const options = (key) => (key === "validated" ? ["Validate", "Nevalidate"]
    : key === "operation" ? Object.keys(objectChoices) : [...new Set(all.flatMap((r) => (key === "supplier" ? r.supplier.split(", ") : [read[key](r)])).filter(Boolean))].sort((a, b) => a.localeCompare(b, "ro")));
  // A choice that is not in its list any more, as after another company, would hide every row
  // while the list says that all are shown.
  for (const [key] of filters) if (state[key] && !options(key).includes(state[key])) state[key] = "";
  const rows = all.filter((r) => filters.every(([key]) => !state[key] || matches(key, r, state[key])));
  let chosen = null;
  const filter = ([key, label]) => {
    const found = options(key);
    if (!found.length && !state[key] && !own[name].some(([usual]) => usual === key)) return null;
    const node = pick(label, key, everything[key] ?? (key === "partner" ? (name === "sales" ? "Toți clienții" : "Toți furnizorii") : "Toate"), found.map((o) => [o, o]), state[key]);
    node.addEventListener("change", guarded(async (e) => { e.stopPropagation(); state[key] = e.target.value; await open(app.screen); }));
    const cards = { name: "/items", supplier: "/suppliers", partner: name === "sales" ? "/customers" : "/suppliers" }[key];
    if (cards) noteNames(node, cards);
    return node;
  };
  const head = () => docHead(title, "", "", [`Perioada ${roDate(span.from)} - ${roDate(span.to)}`, ...filters.filter(([key]) => state[key]).map(([key, label]) => `${label}: ${state[key]}`)]);
  const price = (r) => money(short(r.price, 2));
  const totalRow = (cells, lines, columns) => [...cells, ...columns.map((key) => money(sum(lines, (r) => r[key] ?? "0")))];
  const cumulatedBy = (key, label) => () => {
    const totals = new Map();
    for (const r of rows) totals.set(r[key], [...(totals.get(r[key]) ?? []), r]);
    printSheet(...head(), table([label, "UM", "Cantitate", "Valoare"],
      [...[...totals].sort(([a], [b]) => a.localeCompare(b, "ro")).map(([group, list]) => [group, list[0].unit, short(sum(list, (r) => r.quantity)), money(sum(list, (r) => r.value))]),
        totalRow(["Total", "", ""], rows, ["value"])]));
  };
  const listed = () => printSheet(...head(), table(["Data", "Nr. doc.", "Denumire", "UM", "Gestiune", "Cantitate", "Preț", "Valoare"],
    [...rows.map((r) => [roDate(r.date), r.number, r.name, r.unit, r.warehouse, short(r.quantity), price(r), money(r.value)]),
      totalRow(["", "", "Total", "", "", "", ""], rows, ["value"])]));
  // The printed reports of purchases and sales, grouped and named as in the reference program.
  const goods = name === "sales" ? "vânzărilor" : "aprovizionărilor";
  const tradeHead = (variant) => docHead(`Situația ${goods}${variant}`, "", "", [`Perioada ${roDate(span.from)} - ${roDate(span.to)}`,
    ...filters.filter(([key]) => state[key]).map(([key, label]) => `${label}: ${state[key]}`)]);
  const sales = name === "sales";
  const added = (lines, key) => money(sum(lines, (r) => r[key] ?? "0"));
  // The markup over the cost, also in the totals.
  const share = (lines) => {
    const markup = Number(sum(lines, (r) => r.markup ?? "0"));
    const cost = Number(sum(lines, (r) => r.value)) - markup;
    return cost > 0 ? ((markup * 100) / cost).toFixed(2) : "0.00";
  };
  const markupCells = (lines) => (sales ? [added(lines, "markup"), share(lines)] : []);
  const markupHeads = sales ? ["Adaos", "%"] : [];
  const pieces = (lines) => short(lines.reduce((all, r) => all + Number(r.quantity), 0).toFixed(3));
  const byWarehouse = (heads, cells, totals, heading = () => tradeHead("")) => () => {
    const places = [...new Set(rows.map((r) => r.warehouse))].sort((a, b) => a.localeCompare(b, "ro"));
    printSheet(...heading(), ...places.map((place) => {
      const lines = rows.filter((r) => r.warehouse === place);
      return el("section", { class: "group" }, el("h2", {}, `Gestiunea: ${place || "Nedefinit"}`),
        table(heads, [...lines.map(cells), totals("Total pe gestiune", lines)]));
    }), table(heads, [totals("Total general", rows)]));
  };
  const situation = byWarehouse(["Data", "Nr. doc.", "Denumire", "Cod", "UM", "Cantitate", "Preț", "Valoare", ...markupHeads],
    (r) => [roDate(r.date), r.number, r.name, r.code, r.unit, short(r.quantity), money(r.price), money(r.value), ...markupCells([r])],
    (label, lines) => ["", "", label, "", "", "", "", added(lines, "value"), ...markupCells(lines)]);
  const detailedSituation = byWarehouse(["Data", "Nr. doc.", "Denumire", "Cod", "UM", "TVA %", "Cantitate", "Preț", "Valoare", "TVA", "Total", partner, ...markupHeads],
    (r) => [roDate(r.date), r.number, r.name, r.code, r.unit, r.rate === null ? "" : short(r.rate), short(r.quantity), money(r.price), money(r.value),
      money(r.vat ?? "0.00"), money(r.total ?? r.value), r.partner, ...markupCells([r])],
    (label, lines) => ["", "", label, "", "", "", "", "", added(lines, "value"), added(lines, "vat"), added(lines, "total"), "", ...markupCells(lines)]);
  /** One line for each article or partner and unit, with the average price. */
  const cumulatedTrade = (variant, title_, keyOf, first) => () => {
    const groups = new Map();
    for (const r of rows) groups.set(keyOf(r), [...(groups.get(keyOf(r)) ?? []), r]);
    const lines = [...groups].sort(([a], [b]) => a.localeCompare(b, "ro")).map(([, list]) => {
      const quantity = list.reduce((all, r) => all + Number(r.quantity), 0);
      return [...first(list[0]), list[0].unit, pieces(list), quantity ? (Number(sum(list, (r) => r.value)) / quantity).toFixed(4) : "", added(list, "value"), ...markupCells(list)];
    });
    printSheet(...tradeHead(` cumulată pe ${variant}`), table([title_, "Cod", "UM", "Cantitate", "Preț", "Valoare", ...markupHeads],
      [...lines, ["Total", "", "", "", "", added(rows, "value"), ...markupCells(rows)]]));
  };
  // The printed reports of consumption, as the reference program: by warehouse, and one line for each article.
  const consumedHead = (variant) => () => docHead(`Situația consumurilor${variant}`, "", "", [`Perioada ${roDate(span.from)} - ${roDate(span.to)}`,
    ...filters.filter(([key]) => state[key]).map(([key, label]) => `${label}: ${state[key]}`)]);
  const consumed = byWarehouse(["Data", "Nr. doc.", "Denumire", "Cod", "UM", "Cantitate", "Preț", "Valoare"],
    (r) => [roDate(r.date), r.number, r.name, r.code, r.unit, short(r.quantity), money(short(r.price, 4)), money(r.value)],
    (label, lines) => ["", "", label, "", "", "", "", added(lines, "value")], consumedHead(""));
  const consumedByArticle = () => {
    const groups = new Map();
    for (const r of rows) {
      const key = `${r.name}\t${r.code}\t${r.unit}`;
      groups.set(key, [...(groups.get(key) ?? []), r]);
    }
    const lines = [...groups].sort(([a], [b]) => a.localeCompare(b, "ro")).map(([, list]) => {
      const quantity = list.reduce((all, r) => all + Number(r.quantity), 0);
      return [list[0].name, list[0].code, list[0].unit, pieces(list), quantity ? money((Number(sum(list, (r) => r.value)) / quantity).toFixed(4)) : "", added(list, "value")];
    });
    printSheet(...consumedHead(" cumulată pe articole")(), table(["Denumire", "Cod", "UM", "Cantitate", "Preț", "Valoare"], [...lines, ["Total", "", "", "", "", added(rows, "value")]]));
  };
  // The inventory objects by warehouse; an entry also says when it went into use and out.
  const objectDays = (r) => (state.situation === "Intrări" ? [r.used_on ? roDate(r.used_on) : "", r.scrapped_on ? roDate(r.scrapped_on) : ""] : []);
  const objectHead = [...(state.situation === "Intrări" ? ["Data intr.", "Data fol.", "Data cas."] : ["Data"]), "Nr. doc.", "Denumire", "Cod", "UM", "Cantitate", "Preț", "Valoare"];
  const objects = byWarehouse(objectHead,
    (r) => [roDate(r.date), ...objectDays(r), r.number, r.name, r.code, r.unit, short(r.quantity), money(short(r.price, 4)), money(r.value)],
    (label, lines) => [...objectHead.map((_, i) => (i === objectHead.indexOf("Denumire") ? label : "")).slice(0, -1), added(lines, "value")],
    () => docHead(state.situation === "Intrări" ? "Intrări obiecte de inventar" : title, "", "", [`Perioada ${roDate(span.from)} - ${roDate(span.to)}`,
      ...filters.filter(([key]) => state[key]).map(([key, label]) => `${label}: ${state[key]}`)]));
  const byArticle = cumulatedTrade("articole", "Denumire", (r) => `${r.name}\n${r.code}\n${r.unit}`, (r) => [r.name, r.code]);
  const byPartner = cumulatedTrade(sales ? "clienți" : "furnizori", "Denumire", (r) => `${r.partner}\n${r.partner_code}\n${r.unit}`, (r) => [r.partner, r.partner_code]);
  const chosenRow = (work) => () => (chosen ? work(chosen) : say("Selectați un rând", true));
  const period = (...further) => periodOf(root, () => open(app.screen), ...filters.map(filter), ...further);
  // These give paper, as "Tipărire" does, and show the printer.
  const paper = (name, work) => { const node = button(name, work); node.prepend(icon("print")); return node; };
  const bar = el("div", { class: "bar" },
    button("Fișa articolului", chosenRow(async (r) => {
      if (!r.item) return say("Rândul nu are articol", true);
      app.card.item = r.item;
      await open("itemCard", { span });
    })),
    button("Deschide operația", chosenRow((r) => openOperation(r.screen, r.document, r.date, r.kind))),
    ...(name === "production" ? [] : [
      ...(trade
        ? [paper("Situație", situation), paper("Situație detaliată", detailedSituation), paper("Articole", byArticle), paper(sales ? "Clienți" : "Furnizori", byPartner)]
        : name === "consumption"
          ? [paper("Situație", consumed), paper("Cumulat pe articole", consumedByArticle)]
          : name === "objects"
          ? [paper("Situație", objects), paper("Cumulat pe articole", cumulatedBy("name", "Articol"))]
          : [paper("Situație", listed), paper("Cumulat pe articole", cumulatedBy("name", "Articol"))])]));
  const narrowed = filters.filter(([key]) => state[key]).map(([key, label]) => `${label}: ${state[key]}`);
  return { rows, bar, period, chosen: narrowed, select: (r) => { chosen = r; }, situation: state.situation, print: name === "objects" ? objects : null };
}

/** The rows that the choices leave on the screen. */
export function visible(rows, status, span, items) {
  // The VAT rate is that of the article.
  const rated = new Set(items.filter((i) => !status.vat || String(Number(i.vat)) === status.vat).map((i) => i.id));
  const oldest = status.by_date && status.age ? new Date(`${span.to}T00:00:00`) - Number(status.age) * 86_400_000 : null;
  return rows.filter((r) => rated.has(r.item) && (!status.unit || r.unit === status.unit)
    && (!status.hide || [r.initial, r.received, r.issued, r.left, r.ordered_in, r.ordered_out, r.left_value].some((v) => Number(v)))
    && (oldest === null || new Date(`${r.date}T00:00:00`) <= oldest));
}
