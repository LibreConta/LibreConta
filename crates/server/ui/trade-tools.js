// The extra tools of the purchase and sale screens, in lei and in currency: delivery notes,
// orders, discount, associated costs, serials, vouchers, sale prices, NIR and receipts.
import { docHead, signatures, warrantyForm, weightAnnex } from "./goods.js";
import { panel, printSheet, raw, small, table, tickBox } from "./panel.js";
import { invoiceDialog, mailInvoice } from "./invoice-print.js";
import { lineImport } from "./sales-tools.js";
import { serialWindow } from "./serials.js";
import { openOperation } from "./stock.js";
import { choosePayment, quickEntry, sendReceipt } from "./retail.js";
import { allowed, amount, app, ask, book, button, cents, date, el, field, flag, grid, choice, check, guarded, idOrNull, lookup, money, nextCode, query, roDate, say, short, text, typed, values, open, must } from "./ui.js";

/** `3+4*2` in a quantity field is 11: products first, then the sum. */
export function evaluate(typedText) {
  const terms = typedText.replace(/\s/g, "").replaceAll(",", ".");
  if (!/^-?\d+(\.\d+)?([+*]-?\d+(\.\d+)?)*$/.test(terms)) return typedText;
  const result = terms.split("+").reduce((sum, term) => sum + term.split("*").reduce((p, f) => p * Number(f), 1), 0);
  return short(result.toFixed(3));
}

/** Plus, star and the arrows in a quantity field. */
export function quantityKeys(input, changed) {
  input.addEventListener("keydown", (event) => {
    if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
    event.preventDefault();
    input.value = short((Number(evaluate(input.value) || 0) + (event.key === "ArrowUp" ? 1 : -1)).toFixed(3));
    changed();
  });
  input.addEventListener("change", () => { input.value = evaluate(input.value); changed(); });
}

const decimalText = (n) => n.toFixed(2);

/** Lines of delivery notes or orders that the document can take. */
function picking(ctx, title, head, rows, describe, send) {
  const inputs = rows.map((r) => {
    const quantity = small(`Cantitate facturată ${describe(r)[0]}`, "");
    const all = tickBox(`Integral ${describe(r)[0]}`, false, () => { quantity.value = all.checked ? short(describe(r)[1], 3) : ""; });
    return { r, quantity, all };
  });
  const warehouse = lookup("Gestiune (pentru comenzi)", "warehouse", ctx.warehouses.filter((w) => w.kind === "quantity"), null);
  const chosen = () => inputs.filter((i) => i.quantity.value.trim()).map((i) => ({ r: i.r, quantity: raw(i.quantity.value) }));
  panel(ctx.holder, title, [
    el("div", { class: "wide" }, table([...head, "Cant. facturată", "Integral"],
      inputs.map(({ r, quantity, all }) => [...describe(r)[2], quantity, all]))),
    title.includes("comenzi") ? warehouse : null,
  ], async (v) => {
    await send(chosen(), idOrNull(v.warehouse ?? ""));
    await ctx.reload();
    say("Liniile au fost preluate");
  }, "Accept");
}

async function notes(ctx) {
  const doc = ctx.current;
  const load = async (recent) => {
    const rows = await book("GET", `/documents/${doc.id}/note-lines${query({ recent })}`);
    // The columns of the reference program.
    picking(ctx, "Asociere articole din avize",
      ["Nr. aviz", "Data", "Denumire", "Cod", "%", "Cantitate", "Preț unitar", "Valoare", "TVA", "Cant. nefacturată"], rows,
      (l) => [`${l.number} ${l.name}`, l.remaining, [l.number, roDate(l.date), l.name, l.code, short(l.rate), short(l.quantity, 3), money(short(l.price, 2)), money(l.value), money(l.vat), short(l.remaining, 3)]],
      (chosen) => book("POST", `/documents/${doc.id}/note-lines`, chosen.map((c) => ({ note_line: c.r.id, quantity: c.quantity }))));
    const only = check("Numai avize mai noi de 31 zile", "recent", recent, { onchange: (e) => load(e.target.checked) });
    ctx.holder.querySelector("h2").after(el("div", { class: "bar" }, only));
  };
  await load(true);
}

async function orders(ctx) {
  const doc = ctx.current;
  const rows = await book("GET", `/documents/${doc.id}/order-lines`);
  const left = (l) => (Number(l.quantity) - Number(l.invoiced)).toFixed(3);
  picking(ctx, "Asociere comenzi", ["Document", "Denumire", "Cantitate rămasă", "Preț unitar"], rows,
    ([o, l]) => [`${o.number} ${l.name}`, left(l), [`Comanda ${o.number} din ${roDate(o.date)}`, l.name, short(left(l), 3), money(short(l.price, 2))]],
    (chosen, warehouse) => book("POST", `/documents/${doc.id}/order-lines`, chosen.map((c) => ({ order_line: c.r[1].id, quantity: c.quantity, warehouse }))));
}

function discount(ctx) {
  const doc = ctx.current;
  const result = el("div", { class: "wide" });
  // The discount of each line, when the user corrected the computed one.
  let corrected = [];
  // What is typed, as a discount of the value without VAT: of the value or of the total, or
  // down to a final one.
  const taken = (v) => {
    const typed_ = Number(typed(v.value));
    const share = Number(doc.total) ? Number(doc.value) / Number(doc.total) : 1;
    const of = { current: typed_, total: typed_ * share, final: Number(doc.value) - typed_, final_total: (Number(doc.total) - typed_) * share };
    return decimalText(of[v.on]);
  };
  const body = (v) => ({
    kind: v.financial ? "financial" : v.commercial ? "commercial" : "lines",
    value: v.value ? taken(v) : null, percent: v.value || !v.percent ? null : typed(v.percent),
    per_article: v.per_article, describe: v.describe, lines: corrected,
  });
  const form = panel(ctx.holder, "Repartizare discount", [
    choice("Discountul se acordă la", "on", [["current", "Valoare actuală"], ["total", "Total actual (valoare + TVA)"],
      ["final", "Valoare finală"], ["final_total", "Total final (valoare + TVA)"]], "current"),
    field("Valoare discount", "value", "", { inputmode: "decimal" }),
    field("Procent discount", "percent", "", { inputmode: "decimal" }),
    check("Discount financiar", "financial", true),
    check("Reducere comercială", "commercial"),
    check("Poziții distincte pentru fiecare articol", "per_article"),
    check("Generează informații suplimentare", "describe", true),
    result,
  ], async (v) => {
    await book("POST", `/documents/${doc.id}/discount`, body(v));
    await ctx.reload();
    say("Discountul a fost repartizat");
  }, "Accept");
  const input = (name) => form.querySelector(`[name=${name}]`);
  const preview = async () => {
    const v = values(form);
    if (!v.value && !v.percent) return result.replaceChildren();
    const shares = await book("POST", `/documents/${doc.id}/discount-preview`, body(v));
    const total = shares.reduce((s, x) => s + Number(x.discount), 0);
    const whole = shares.reduce((s, x) => s + Number(x.value), 0);
    if (v.value) input("percent").value = whole ? (total * 100 / whole).toFixed(2) : "";
    else if (v.on === "current") input("value").value = decimalText(total);
    const typedShares = shares.map((s) => small(`Discount ${s.name}`, s.discount, { inputmode: "decimal" }));
    result.replaceChildren(table(["Denumire", "Valoare", "Discount", "%", "Valoare finală"],
      [...shares.map((s, i) => [s.name, money(s.value), typedShares[i], s.percent, money(s.remaining)]),
        ["Total", money(decimalText(whole)), money(decimalText(total)), "", money(decimalText(whole - total))]]),
    // Takes the corrected discounts: their sum becomes the discount of the document.
    button("Reglare discount", guarded(async () => {
      corrected = shares.map((s, i) => ({ line: s.line, amount: typed(typedShares[i].value || "0") }));
      input("percent").value = "";
      input("on").value = "current";
      input("value").value = decimalText(corrected.reduce((sum_, c) => sum_ + Number(c.amount), 0));
      await preview();
    })));
  };
  input("value").addEventListener("change", () => { corrected = []; input("percent").value = ""; preview(); });
  input("percent").addEventListener("change", () => { corrected = []; input("value").value = ""; preview(); });
  input("on").addEventListener("change", () => { corrected = []; preview(); });
  for (const [on, off] of [["financial", "commercial"], ["commercial", "financial"]]) {
    input(on).addEventListener("change", () => { if (input(on).checked) input(off).checked = false; });
  }
}

/** "Facturi asociate": transport invoices typed inside the purchase, and links to listed ones. */
async function costs(ctx) {
  const doc = ctx.current;
  const [typedRows, suppliers] = await Promise.all([book("GET", `/documents/${doc.id}/associated`), book("GET", "/suppliers")]);
  const locked = doc.validated;
  const listed = locked ? [] : await book("GET", `/documents/${doc.id}/cost-documents`);
  const slot = el("div");
  let chosen = null;
  const again = async () => {
    await ctx.reload();
    say("Salvat");
  };
  const edit = (existing) => {
    // One typed inside a purchase in currency is in the same currency until changed.
    const a = existing ?? { number: "", partner: null, type: doc.currency ? "T" : "", cash_vat: false, date: doc.date, due: "", value: "", vat: "", total: "", rate: app.settings.vat === "none" ? "0" : "21", currency: doc.currency ?? "" };
    let ownVat = Boolean(existing);
    const form = panel(slot, existing ? `Factura ${a.number}` : "Factură asociată nouă", [
      field("Nr. doc.", "number", a.number, { required: true }),
      must(lookup("Furnizor", "partner", suppliers, a.partner)),
      choice("Tip", "kind", [["", ""], ["T", "T - Taxare inversă"], ["e", "e - Exceptate de la AMEF"], ["M", "M - Factură simplificată"]], a.type),
      check("TVA I", "cash_vat", a.cash_vat),
      field("Data", "date", a.date, { type: "date", required: true }),
      field("Scadent", "due", a.due ?? "", { type: "date" }),
      field("Moneda", "currency", a.currency ?? "", { placeholder: "lei", size: 4 }),
      field("Curs", "exchange", a.exchange ? short(a.exchange, 4) : "", { inputmode: "decimal", placeholder: "BNR" }),
      field("Valoare", "value", a.currency ? a.value_fx : a.value, { inputmode: "decimal", required: true }),
      field("Cota TVA %", "rate", short(a.rate), { inputmode: "decimal" }),
      field("TVA (lei)", "vat", a.vat, { inputmode: "decimal" }),
      field("Total (lei)", "total", a.total, { readonly: true }),
    ], async (v) => {
      await book(existing ? "PUT" : "POST", `/documents/${doc.id}/associated${existing ? `/${existing.id}` : ""}`, {
        number: v.number, partner: Number(v.partner), kind: v.kind, cash_vat: v.cash_vat, date: v.date, due: v.due || null,
        value: typed(v.value), rate: raw(v.rate), vat: ownVat && v.vat ? typed(v.vat) : null,
        currency: v.currency.trim().toUpperCase(), exchange: v.exchange ? raw(v.exchange) : null,
      });
      await again();
    });
    const input = (name) => form.querySelector(`[name=${name}]`);
    const compute = () => {
      // The lei of a currency value are known here only with a typed rate.
      const exchange = input("currency").value.trim() ? Number(raw(input("exchange").value || "0").replace(",", ".")) : 1;
      const value = Number(typed(input("value").value || "0")) * exchange;
      if (!ownVat) input("vat").value = (Math.round(value * Number(raw(input("rate").value).replace(",", "."))) / 100).toFixed(2);
      input("total").value = (value + Number(typed(input("vat").value || "0"))).toFixed(2);
    };
    input("value").addEventListener("input", compute);
    for (const name of ["currency", "exchange"]) input(name).addEventListener("input", compute);
    input("rate").addEventListener("input", () => { ownVat = false; compute(); });
    input("vat").addEventListener("input", () => { ownVat = true; compute(); });
  };
  const pay = async (a) => {
    const start = await book("GET", `/documents/${a.id}/payment`);
    panel(slot, `Plată ${a.number}`, [
      field("Data", "date", start.date, { type: "date" }), field("Cont", "account", start.account, { list: "account-list" }),
      field("Suma", "amount", start.amount, { inputmode: "decimal" }), field("Nr. document", "number", start.number),
    ], async (v) => {
      await book("POST", `/documents/${a.id}/payment`, { date: v.date, account: v.account, number: v.number, amount: typed(v.amount) });
      await again();
    });
  };
  const selected = (work) => () => (chosen ? work(chosen) : say("Selectați o factură", true));
  const invoices = grid([text("Nr. doc.", "number"), text("Cod", "partner_code"), text("Furnizor", "partner_name"), text("Tip", "type"), flag("TVA I", "cash_vat"),
    date("Data", "date"), date("Scadent", "due"), text("Moneda", "currency"), amount("Valoare (valută)", (a) => a.value_fx), amount("Valoare", (a) => a.value), amount("TVA", (a) => a.vat), amount("Total", (a) => a.total),
    amount("Neachitat", (a) => a.unpaid)], typedRows, { remember: (a) => { chosen = a; } });
  const boxes = listed.map((r) => tickBox(`Asociază ${r.number}`, r.linked));
  ctx.holder.replaceChildren(el("h2", {}, "Intrări asociate facturii"),
    el("div", { class: "bar" },
      button("Adaug factură", () => edit(null), { disabled: locked }),
      button("Modific factura", selected(edit), { disabled: locked }),
      button("Șterg factura", selected(async (a) => {
        if (!await ask(`Ștergeți factura asociată ${a.number}?`)) return;
        await book("DELETE", `/documents/${doc.id}/associated/${a.id}`);
        await again();
      }), { disabled: locked }),
      button("Plata facturii", selected((a) => {
        if (a.currency) return say("Factura în valută se plătește din registrul în valută", true);
        return cents(a.unpaid) ? pay(a) : say("Factura nu are sume de plată", true);
      }), { disabled: !locked }),
      button("Închid", () => ctx.holder.replaceChildren())),
    invoices, slot,
    ...(listed.length ? [el("h2", {}, "Sau o factură din lista de intrări"),
      table(["Ok", "Număr", "Furnizor", "Valoare"], listed.map((r, i) => [boxes[i], r.number, r.partner, money(r.value)])),
      el("div", { class: "bar" }, button("Asociez facturile bifate", async () => {
        await book("PUT", `/documents/${doc.id}/cost-documents`, { ids: listed.filter((_, i) => boxes[i].checked).map((r) => r.id) });
        await ctx.reload();
        say("Costul a fost repartizat");
      }))] : []));
}

async function serials(ctx) {
  const line = ctx.line();
  if (!line) return say("Selectați o linie", true);
  const extras = await book("GET", `/documents/${ctx.current.id}/extras`);
  // A sale takes pieces out, and so does a return to the supplier.
  const out = (ctx.direction === "out") !== (Number(line.quantity) < 0);
  const free = line.item && out ? await book("GET", `/available-serials${query({ item: line.item })}`) : null;
  serialWindow(ctx.holder, { name: line.name, code: line.code, saved: extras.serials[line.id] ?? [], free, path: `/documents/${ctx.current.id}/lines/${line.id}/serials` });
}

/** Lines without an article: the whole quantity is used, booked and printed. */
async function freeConsumption(ctx, useOfObjects, lines) {
  const doc = ctx.current;
  // Without the stock screens each account has its own window, as in the reference program.
  const account = lines[0].account;
  const own = lines.filter((l) => l.account === account);
  const title = `${useOfObjects ? "Dare în folosință ob. inventar" : "Bon de consum"} cont ${account}`;
  const rows = () => table(["Denumire", "UM", "Cantitate", "Valoare"], own.map((l) => [l.name, l.unit, short(l.quantity), money(l.value)]));
  const paper = () => printSheet(el("h1", {}, `${title} - factura ${doc.number} din ${roDate(doc.date)}`), el("p", {}, `${app.firm.name} | ${doc.partner_name}`), rows(),
    el("p", {}, "Predat: ______________    Primit: ______________"));
  panel(ctx.holder, title, [field("Data", "date", doc.date, { type: "date" }), field("Nr.", "number", doc.number),
    el("p", { class: "wide note" }, "Accept înregistrează articolele contabile."),
    el("div", { class: "wide" }, rows(), button("_Tipărire", paper))], async (v) => {
    await book("POST", `/documents/${doc.id}/free-consumption`, { use_of_objects: useOfObjects, account, date: v.date, number: v.number });
    const left = await book("GET", `/documents/${doc.id}/free-consumption${query({ use_of_objects: useOfObjects })}`);
    if (left.length) return freeConsumption(ctx, useOfObjects, left);
    await ctx.reload();
    say("Articolele contabile au fost înregistrate");
  }, "Accept");
}

/**
 * One link for materials and for inventory objects, as in the reference program: their vouchers open filled and
 * not validated, so that they can be changed first.
 */
async function vouchers(ctx) {
  const doc = ctx.current;
  const made = await book("POST", `/documents/${doc.id}/vouchers`, {});
  if (!made.length) {
    const free = await Promise.all([false, true].map((objects) => book("GET", `/documents/${doc.id}/free-consumption${query({ use_of_objects: objects })}`)));
    const at = free.findIndex((lines) => lines.length);
    if (at < 0) return say("Intrarea nu are articole de consum sau obiecte de inventar", true);
    return freeConsumption(ctx, at === 1, free[at]);
  }
  // The consumption voucher comes in front when there are both.
  for (const voucher of made.toReversed()) await openOperation(voucher.kind === "use" ? "objectUse" : "consumption", voucher.id, voucher.date);
  say(`${made.map((v) => `${v.kind === "use" ? "Dare în folosință" : "Bon de consum"} nr. ${v.number}`).join(", ")}: verificați și validați`);
}

async function salePrices(ctx) {
  const doc = ctx.current;
  const load = async (percent) => {
    const rows = await book("GET", `/documents/${doc.id}/sale-prices${query(percent ? { percent } : {})}`);
    if (!rows.length) return say("Documentul nu are linii de stoc", true);
    const inputs = rows.map((r) => small(`Preț ${r.name}`, short(r.proposed, 2)));
    const form = panel(ctx.holder, "Calcul preț vânzare", [
      field("Adaos %", "percent", percent ?? "", { inputmode: "decimal" }),
      el("div", { class: "wide" }, table(["Denumire", "Cost unitar", "Preț vechi cu TVA", "Adaos %", "Preț nou cu TVA"],
        // The cost and the percent are not sent to a user who may not see the markup.
        rows.map((r, i) => [r.name, r.cost === null ? "" : money(short(r.cost, 2)), money(short(r.price_with_vat, 2)), r.percent ?? "", inputs[i]]))),
    ], async () => {
      await book("POST", "/sale-prices", rows.map((r, i) => ({ item: r.item, price_with_vat: raw(inputs[i].value) })));
      await ctx.reload();
      say("Prețurile de vânzare au fost salvate în Articole");
    });
    form.querySelector("[name=percent]").addEventListener("change", (e) => load(typed(e.target.value)));
  };
  await load(null);
}

/**
 * `Calcul preț de vânzare` of the article of a purchase line: the markup over each of its
 * purchase prices gives the first price, and the second price stands beside it.
 */
async function linePrices(ctx) {
  const line = ctx.line();
  if (!line?.item) return say("Selectați o linie cu articol", true);
  const data = await book("GET", `/items/${line.item}/price-panel`);
  const rate = 1 + Number(data.vat) / 100;
  const costs = [["Minim", data.min], ["Mediu", data.average], ["Maxim", data.max]].filter(([, cost]) => cost !== null);
  const markups = costs.map(([name]) => small(`Adaos % ${name}`));
  const prices = [["Preț vânzare 1 fără TVA", "net1"], ["Preț vânzare 1 cu TVA", "gross1"], ["Preț vânzare 2 fără TVA", "net2"], ["Preț vânzare 2 cu TVA", "gross2"]]
    .map(([label, name]) => field(label, name, "", { inputmode: "decimal" }));
  const form = panel(ctx.holder, "Calcul preț de vânzare", [
    el("p", { class: "wide note" }, `${data.name} | TVA ${short(data.vat)}%`),
    el("div", { class: "wide" }, table(["Preț de achiziție", "Valoare fără TVA", "Adaos %"], costs.map(([name, cost], i) => [name, money(short(cost, 4)), markups[i]]))),
    ...prices,
  ], async (v) => {
    await book("POST", `/items/${line.item}/price-panel`, { price_with_vat: raw(v.gross1), second: v.net2 ? raw(v.net2) : null });
    await ctx.reload();
    say("Prețurile de vânzare au fost salvate în Articole");
  });
  const input = (name) => form.querySelector(`[name=${name}]`);
  const read = (node) => Number(node.value.replace(",", "."));
  const put = (node, value) => { node.value = value ? short(value.toFixed(4), 2) : ""; };
  // Each markup follows the first price, and the first price follows a typed markup.
  const follow = () => {
    for (const [i, [, cost]] of costs.entries()) markups[i].value = Number(cost) && read(input("net1")) ? ((read(input("net1")) / Number(cost) - 1) * 100).toFixed(2) : "";
  };
  for (const [net, gross] of [["net1", "gross1"], ["net2", "gross2"]]) {
    input(net).addEventListener("input", () => { put(input(gross), read(input(net)) * rate); follow(); });
    input(gross).addEventListener("input", () => { put(input(net), read(input(gross)) / rate); follow(); });
  }
  for (const [i, [, cost]] of costs.entries()) {
    markups[i].addEventListener("change", () => {
      put(input("net1"), Number(cost) * (1 + read(markups[i]) / 100));
      put(input("gross1"), read(input("net1")) * rate);
      follow();
    });
  }
  put(input("gross1"), Number(data.price_with_vat));
  put(input("net1"), Number(data.price_with_vat) / rate);
  put(input("net2"), Number(data.second ?? 0));
  put(input("gross2"), Number(data.second ?? 0) * rate);
  follow();
}

/**
 * The receiving note of one purchase, as nodes. What the associated invoices (transport) added
 * to a line is in its value and unit price.
 */
async function receivingNote(doc, v) {
  const data = await book("GET", `/documents/${doc.id}`);
  const lines = data.lines.filter((l) => !v.stock || l.account.startsWith("3"));
  if (!lines.length) return null;
  // The value is what goes into stock: with transport, customs charges, excise and the VAT that
  // cannot be deducted.
  const { acquisitions } = await book("GET", `/documents/${doc.id}/extras`);
  const places = await book("GET", "/warehouses");
  const rows = lines.map((l) => {
    const value = Number(acquisitions[l.id].value);
    return { ...l, value, vat: acquisitions[l.id].vat, price: Number(l.quantity) ? value / Number(l.quantity) : 0 };
  });
  const sum = (key) => rows.reduce((all, l) => all + Number(l[key]), 0);
  const received = [...new Set(lines.map((l) => places.find((w) => w.id === l.warehouse)).filter(Boolean))];
  return [
    ...docHead(v.title, doc.internal ?? "", doc.date, [
      `Furnizor: ${doc.partner_name}, cod ${doc.partner_code} | Document ${doc.number} din ${roDate(doc.date)}`,
      `Gestiunea: ${received.map((w) => w.name).join(", ") || "Globală"}`, doc.notes]),
    table(["Cod", "Denumire", "UM", "Cont", "Cantitate", "Preț unitar", "Valoare", "TVA"],
      [...rows.map((l) => [l.code, l.notes ? el("div", {}, l.name, el("br"), el("small", {}, l.notes)) : l.name, l.unit, l.account, short(l.quantity, 3), money(l.price.toFixed(4)), money(decimalText(l.value)), money(l.vat)]),
        ["", "Total", "", "", "", "", money(decimalText(sum("value"))), money(decimalText(sum("vat")))]]),
    el("p", {}, `Total valoare + TVA: ${money(decimalText(sum("value") + sum("vat")))}`),
    signatures([[v.first], [v.second, received.map((w) => w.keeper).filter(Boolean).join(", ")]])];
}

function receivingNotes(ctx) {
  panel(ctx.holder, "Tipărire NIR", [
    choice("Tipăresc", "what", [["one", "Documentul selectat"], ["all", "Toate documentele din listă"]], "one"),
    check("Numai intrări aferente stocurilor (conturi din clasa 3)", "stock"),
    check("Fiecare document pe pagină separată", "pages"),
    field("Titlu", "title", "Notă de recepție și constatare de diferențe"),
    field("Prima semnătură", "first", "Comisia de recepție"),
    field("A doua semnătură", "second", "Primit în gestiune"),
  ], async (v) => {
    const wanted = v.what === "one" ? [ctx.current] : ctx.rows.filter((d) => d.validated);
    const notes = [];
    for (const doc of wanted.filter(Boolean)) {
      const nodes = await receivingNote(doc, v);
      if (nodes) notes.push(el("div", { class: v.pages ? "paper page" : "paper" }, ...nodes.filter(Boolean)));
    }
    if (!notes.length) return say("Nu există linii de recepționat", true);
    printSheet(...notes);
  }, "_Tipărire");
}

async function receiptFile(ctx) {
  if (!ctx.current.validated) return say("Selectați o ieșire validată", true);
  const payment = await choosePayment(ctx.current.id);
  if (payment) await sendReceipt(ctx.current.id, payment);
}

/** The reference program's "Garanție" of a sale: the certificate of the articles of the invoice. */
async function warranty(holder, id) {
  const [data, items] = await Promise.all([book("GET", `/print/invoice/${id}`), book("GET", "/items")]);
  const c = data.customer;
  const source = { title: `${data.title} ${data.number} din ${roDate(data.date)}`, date: data.date, number: data.number, notes: data.notes,
    buyer: { name: c.name, tax_code: data.person ? "" : c.tax_code, trade_register: c.trade_register, address: [c.address, c.city, c.county].filter(Boolean).join(", ") } };
  await warrantyForm(holder, source, data.lines.map((l) => ({ ...l, serials: l.serials.join(", "), item: items.find((i) => i.code === l.code) })));
}

async function receipts(ctx) {
  const line = ctx.line();
  if (!line?.item) return say("Selectați o linie cu articol", true);
  const [rows, items] = await Promise.all([book("GET", `/last-receipts${query({ item: line.item, ...(line.warehouse && { warehouse: line.warehouse }) })}`), book("GET", "/items")]);
  const price = items.find((i) => i.id === line.item)?.price_with_vat ?? "0";
  ctx.holder.replaceChildren(el("h2", {}, `Ultimele intrări: ${line.name}`), el("p", { class: "note" }, `Preț de vânzare cu TVA: ${money(short(price, 2))}`),
    table(["Data", "Nr.", "Fel", "Furnizor", "Cantitate", "Preț"], rows.map((r) => [roDate(r.date), r.number, r.source, r.partner, short(r.quantity), money(short(r.price, 2))])));
}

function findSerial(ctx) {
  const result = el("div", { class: "wide" });
  panel(ctx.holder, "Caută serie", [field("Seria (exact)", "serial"), result], async (v) => {
    const rows = await book("GET", `/serials${query({ serial: v.serial })}`);
    result.replaceChildren(rows.length ? table(["Articol", "Operație", "Număr", "Data", "Terț", "Explicație"], rows.map((r) => [r.item, r.operation, r.number, roDate(r.date), r.partner, r.explanation]))
      : el("p", { class: "note" }, "Seria nu a fost găsită."));
  }, "Caută");
}

/** Offers the lines of a purchase on class 2 to "Imobilizări". True when the user went there. */
async function offerAssets(id) {
  if (!allowed("assets")) return false;
  const [first, ...others] = await book("GET", `/documents/${id}/asset-suggestions`);
  if (!first) return false;
  const more = others.length ? ` Documentul mai are ${others.length === 1 ? "o linie" : `${others.length} linii`} de imobilizări, care se adaugă la fel.` : "";
  if (!(await ask(`Doriți înregistrarea imobilizării „${first.name}” în ecranul „Imobilizări”, pentru calculul amortizării?${more}`, true))) return false;
  app.assetDraft = [first, ...others];
  await open("assets");
  return true;
}

/** After validation: a line on 471 or 472 offers a schedule. */
export async function offerDeferrals(id) {
  if (await offerAssets(id)) return undefined;
  const suggestions = await book("GET", `/documents/${id}/deferral-suggestions`);
  for (const s of suggestions) {
    const side = s.kind === "expense" ? "cheltuială" : "venit";
    if (!(await ask(`Linia „${s.notes}” este pe contul ${s.account}. Adăugați o ${side} în avans?`))) continue;
    // The screen opens at once with the values of the line, as in the reference program.
    app.deferral = { ...s, counterpart: s.kind === "expense" ? "628" : "" };
    return open("deferrals");
  }
}

/**
 * The buttons of the tools. `ctx`: direction, current, rows, holder, reload, line (the
 * selected line), warehouses.
 */
export async function documentTools(ctx) {
  const { current: doc, direction } = ctx;
  const purchase = direction === "in";
  const validated = Boolean(doc?.validated);
  const extras = doc ? await book("GET", `/documents/${doc.id}/extras`) : null;
  const note = el("p", { class: "note" });
  if (extras) {
    const shares = Object.values(extras.allocations).reduce((s, x) => s + Number(x), 0);
    const parts = [];
    if (shares) parts.push(`Repartizat din facturile asociate: ${money(decimalText(shares))}`);
    for (const m of extras.markups.filter((m) => Number(m.price_with_vat))) {
      parts.push(`${m.name}: preț vânzare ${money(short(m.price_with_vat, 2))}, adaos ${money(short(m.markup, 2))} (${m.percent}%)`);
    }
    note.textContent = parts.join(" | ");
  }
  const chosen = (work) => () => (ctx.current ? work(ctx) : say("Selectați un document", true));
  const buttons = [
    ...(extras?.open_notes ? [button("Asociere aviz", chosen(notes))] : []),
    ...(extras?.open_orders ? [button("Asociere comenzi", chosen(orders))] : []),
    button("Discount", chosen(discount), { disabled: !doc || validated }),
    ...(purchase ? [button("Facturi asociate (transport)", chosen(costs), { disabled: !doc })] : []),
    button("Serii", chosen(serials), { disabled: !doc || validated }),
    ...(purchase ? [button("Preț vânzare linie", chosen(linePrices), { disabled: !doc })] : []),
    ...(purchase && validated ? [
      button("Bon de consum...", chosen(vouchers)),
      button("Prețuri vânzare", chosen(salePrices)),
    ] : []),
    button("Import linii", chosen((c) => lineImport(c.holder, c.current, c.warehouses, purchase ? "371" : "704", c.reload)), { disabled: !doc || validated }),
    button("Import documente", () => { app.imports = { kind: "invoices" }; return open("importData"); }),
    // Always in the list of prints, which is made once: it asks the chosen purchase its type.
    ...(purchase ? [button("Tipărire factură", chosen((c) => (c.current.type === "L" ? invoiceDialog(c.current)
      : say("Factura se tipărește numai pentru o intrare de tip L, emisă în numele furnizorului", true))))] : []),
    ...(purchase ? [button("Tipărire NIR", () => receivingNotes(ctx)),
      button("Etichete", chosen(async (c) => {
        const data = await book("GET", `/documents/${c.current.id}`);
        // One label for each piece that came in.
        const copies = {};
        for (const l of data.lines) if (l.item) copies[l.item] = (copies[l.item] ?? 0) + Number(l.quantity);
        const ids = Object.keys(copies).map(Number);
        if (!ids.length) return say("Documentul nu are articole", true);
        for (const id of ids) copies[id] = Math.min(500, Math.max(1, Math.round(copies[id])));
        app.labels = { tab: "items", all: true, group: "", copies, ticked: new Set(ids), only: new Set(ids) };
        await open("labels");
      }), { disabled: !doc })]
      : [...(app.options.cash_register && !ctx.currency ? [button("Bon fiscal (fișier)", chosen(receiptFile), { disabled: !doc })] : []),
        button("Tipărire factură", chosen((c) => invoiceDialog(c.current)), { disabled: !doc }),
        button("E-mail client", chosen((c) => mailInvoice(c.current)), { disabled: !doc }),
        button("Anexă coduri și greutăți", chosen(async (c) => {
          const [data, items] = await Promise.all([book("GET", `/documents/${c.current.id}`), book("GET", "/items")]);
          const { barcodeBars } = await import("./retail.js");
          weightAnnex(data.document, data.lines, items, barcodeBars);
        }), { disabled: !doc }),
        button("Garanție", chosen((c) => warranty(c.holder, c.current.id)), { disabled: !doc }),
        ...(ctx.currency ? [] : [button("Operare rapidă", () => quickEntry(ctx.current, async (sale) => { if (sale) app.documents.out.id = sale.id; await ctx.reload(); })), button("Import raport casă", () => open("zReport"))])]),
    button("Ultimele intrări", chosen(receipts), { disabled: !doc }),
    button("Caută serie", () => findSerial(ctx)),
  ];
  return { buttons, note };
}

/** The article of a barcode that no article has, added without leaving the document. */
async function newArticle(barcode, types) {
  const form = el("form", { class: "form" },
    field("Cod", "code", await nextCode("items")), field("Denumire", "name", "", { required: true }), field("UM", "unit", "BUC"),
    field("TVA %", "vat", app.settings.vat === "none" ? "0" : "21", { inputmode: "decimal" }),
    choice("Tip", "item_type", types.map((t) => [t.code, `${t.code} ${t.name}`]), types[0]?.code),
    field("Preț vânz. + TVA", "price_with_vat", "0", { inputmode: "decimal" }),
    field("Cod bare", "barcode", barcode));
  return new Promise((resolve) => {
    const close = (item) => { dialog.close(); dialog.remove(); resolve(item); };
    const dialog = el("dialog", { oncancel: (e) => { e.preventDefault(); close(null); } }, el("h2", {}, "Articol nou"), form);
    form.append(el("div", { class: "bar" }, button("Salvez", async () => {
      const v = values(form);
      close(await book("POST", "/items", { ...v, vat: v.vat || null, price_with_vat: typed(v.price_with_vat) }));
    }, { class: "main" }), button("Renunț", () => close(null))));
    document.body.append(dialog);
    dialog.showModal();
    form.querySelector("[name=name]").focus();
  });
}

/**
 * Scanning into the lines, also while their table has the keys: the line of an article takes
 * one more, an article without a line gets one, and an unknown code can become an article.
 */
export function barcodeField(items, lines, table, types, { add, again }) {
  const box = field("Cod de bare", "barcode", "", {
    onkeydown: guarded(async (event) => {
      if (event.key !== "Enter") return;
      event.preventDefault();
      const code = event.target.value.trim();
      if (!code) return;
      let item = items.find((i) => i.barcode === code || i.code === code);
      event.target.value = "";
      if (!item) {
        if (!(await ask(`Nu există articol cu codul de bare ${code}. Îl adăugăm?`, true))) return;
        item = await newArticle(code, types);
        if (!item) return;
        items.push(item);
      }
      const found = lines.find((l) => l.item === item.id);
      await (found ? again(found) : add(item));
    }),
  });
  table.addEventListener("keydown", (event) => {
    if (event.target === table && /^\d$/.test(event.key) && !event.ctrlKey && !event.altKey) box.querySelector("input").focus();
  });
  return box;
}
