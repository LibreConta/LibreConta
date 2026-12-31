// The point of sale, the Z report, price labels and the trade settings.
import { api } from "./auth.js";
import { panel } from "./common.js";
import { fileField } from "./file-field.js";
import { download, printSheet, small, table, tickBox } from "./panel.js";
import { icon } from "./icons.js";
import { app, ask, book, button, check, choice, el, field, guarded, iso, lookup, money, newDate, open, picture, query, roDate, say, short, show, today, typed, values, wrong } from "./ui.js";

const vatPrice = (item) => item.price_with_vat ?? "0";

/** `Selectez articolul după`: what a typed or scanned text is looked for in. */
const searchedBy = [["barcode", "Cod de bare"], ["code", "Cod"], ["name", "Denumire"]];
function byChoice(state, changed) {
  state.by ??= "barcode";
  const name = `by-${Math.random().toString(36).slice(2)}`;
  return el("fieldset", { class: "bar" }, el("legend", {}, "Selectez articolul după"), ...searchedBy.map(([key, label]) =>
    el("label", { class: "check" }, el("input", { type: "radio", "data-by": key, name, checked: state.by === key, onchange: () => { state.by = key; changed?.(label); } }), label)));
}
/** The article of a text: exactly in the chosen column first, then in the others, then in a name. */
function findArticle(items, text, by) {
  const wanted = text.trim();
  const low = wanted.toLocaleLowerCase("ro");
  const exact = (key) => items.find((i) => wanted && i[key]?.toLocaleLowerCase("ro") === low);
  return exact(by) ?? exact("barcode") ?? exact("code") ?? exact("name") ?? items.find((i) => i.name.toLocaleLowerCase("ro").includes(low));
}
const count_ = (text) => (text.trim() || "1").replace(",", ".");

/**
 * `Operare rapidă` of `Ieșiri`: each Enter puts the article into the chosen sale at once, with
 * its sale price; the same article again adds to its line. `done` draws the sales again.
 */
export async function quickEntry(sale, done) {
  const [items, customers, warehouses, types] = await Promise.all(["/items", "/customers", "/warehouses", "/item-types"].map((p) => book("GET", p)));
  const places = warehouses.filter((w) => w.kind === "quantity");
  const state = (app.pos ??= { warehouse: null, partner: null, another: true, accumulate: false, lines: [], last: null });
  state.warehouse ??= places[0]?.id ?? null;
  let current = sale && !sale.validated ? sale : null;
  const title = el("p", {}), list = el("div", { class: "found" });
  const draw = async () => {
    const data = current ? await book("GET", `/documents/${current.id}`) : { lines: [] };
    if (current) current = data.document;
    title.textContent = current ? `Ieșirea ${current.number} din ${roDate(current.date)}, ${customers.find((c) => c.id === current.partner)?.name ?? ""}. Total: ${money(current.total)} lei` : "Selectați o ieșire nevalidată sau faceți una nouă.";
    list.replaceChildren(table(["Articol", "UM", "Cantitate", "Preț unitar", "Valoare", "TVA", "Total"], data.lines.map((l) => [l.name, l.unit, short(l.quantity), money(short(l.price, 2)), money(l.value), money(l.vat), money(l.total)])));
    return data.lines;
  };
  const quantity = field("Cantitate", "quantity", "1", { inputmode: "decimal", size: 8 });
  const amount_ = quantity.querySelector("input");
  const search = field("Articol", "search", "", { list: "quick-items", size: 30 });
  const box = search.querySelector("input");
  const add = guarded(async () => {
    const text = box.value;
    if (!text.trim()) return;
    if (!current) return say("Selectați o ieșire nevalidată", true);
    const item = findArticle(items, text, state.by);
    if (!item) return say(`Niciun articol: ${text}`, true);
    const lines = await draw();
    const count = count_(amount_.value);
    const same = lines.find((l) => l.item === item.id);
    // The price with VAT holds, so that two at 5.00 are 10.00: the net price is worked out of it.
    const gross = Number(vatPrice(item));
    const worth = (pieces) => (Math.round(pieces * gross * 100) / 100).toFixed(2);
    if (same) {
      const { item_type, warehouse, name, unit, rate, price, deductibility, account, notes, sale_price } = same;
      const pieces = Number(same.quantity) + Number(count);
      // A price that the user changed on the line stays.
      const kept = gross && same.total === worth(Number(same.quantity)) ? { total: worth(pieces) } : { price };
      await book("PUT", `/documents/${current.id}/lines/${same.id}`, { item_type, warehouse, item: item.id, name, unit, rate, deductibility, account, notes, sale_price, quantity: pieces.toFixed(3), ...kept });
    } else {
      const unstocked = types.find((t) => t.code === item.item_type)?.unstocked;
      await book("POST", `/documents/${current.id}/lines`, { item_type: item.item_type, warehouse: unstocked ? null : state.warehouse, item: item.id, quantity: count, ...(gross ? { total: worth(Number(count)) } : { price: item.price ?? "0" }) });
    }
    [box.value, amount_.value] = ["", "1"];
    await draw();
    box.focus();
  });
  box.addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); add(); } });
  amount_.addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); box.focus(); } });
  const pick = (label, key, rows) => {
    const node = lookup(label, key, rows, state[key]);
    node.addEventListener("change", (e) => { state[key] = Number(e.target.value) || null; });
    return node;
  };
  const dialog = panel("Operare rapidă", title,
    el("div", { class: "bar" }, byChoice(state)), el("div", { class: "bar" }, quantity, search),
    el("datalist", { id: "quick-items" }, ...items.map((i) => el("option", { value: i.code }, i.name))), list,
    el("div", { class: "bar" }, pick("Gestiune implicită", "warehouse", places), pick("Client implicit", "partner", customers)),
    el("div", { class: "bar" }, button("Ieșire _nouă", async () => {
      if (!state.partner) return say("Alegeți clientul implicit", true);
      current = await book("POST", "/documents", { direction: "out", kind: "B", number: "", partner: state.partner, date: newDate(), due: null, notes: "" });
      await draw();
      box.focus();
    }), button("Închid", () => dialog.close())));
  dialog.addEventListener("close", guarded(() => done(current)));
  await draw();
  box.focus();
}

/* Point of sale */

async function pos(root) {
  const [items, customers, warehouses, pending, deposits] = await Promise.all(["/items", "/customers", "/warehouses", "/pos/receipts", "/pos/deposits"].map((p) => book("GET", p)));
  const places = warehouses.filter((w) => w.kind === "quantity");
  const state = (app.pos ??= { warehouse: null, partner: null, another: true, accumulate: false, lines: [], last: null });
  state.warehouse ??= places[0]?.id ?? null;
  const reload = () => open("pos");
  // The deposit of the SGR packaging is collected with the sale.
  const deposit = (l) => Number(l.quantity) * Number(deposits[l.item] ?? 0);
  const total = () => money(state.lines.reduce((s, l) => s + Number(l.quantity) * Number(l.price) + deposit(l), 0).toFixed(2));
  const list = el("div");
  const totalLine = el("h2", { class: "sale-total" });
  const quantity = field("Cantitate", "quantity", "1", { inputmode: "decimal" });
  const draw = () => {
    const guaranteed = state.lines.reduce((s, l) => s + deposit(l), 0);
    totalLine.textContent = `Total: ${total()} lei${guaranteed ? ` (din care garanție SGR ${money(guaranteed.toFixed(2))})` : ""}`;
    list.replaceChildren(table(["Articol", "Cantitate", "Preț cu TVA", "Valoare", ""], state.lines.map((l, at) => [
      l.name, short(l.quantity), money(short(l.price, 2)), money((Number(l.quantity) * Number(l.price)).toFixed(2)),
      button("Șterg", () => { state.lines.splice(at, 1); draw(); })])));
  };
  const add = (text) => {
    if (!text.trim()) return;
    const item = findArticle(items, text, state.by);
    if (!item) return say(`Niciun articol: ${text}`, true);
    if (!Number(vatPrice(item))) return say(`${item.name}: nu are preț de vânzare`, true);
    const count = count_(quantity.querySelector("input").value);
    const same = state.lines.find((l) => l.item === item.id);
    if (same) same.quantity = (Number(same.quantity) + Number(count)).toFixed(3);
    else state.lines.push({ item: item.id, name: item.name, quantity: count, price: vatPrice(item) });
    quantity.querySelector("input").value = "1";
    draw();
  };
  // The field is named by the chosen way of looking.
  const search = field(searchedBy.find(([key]) => key === (state.by ?? "barcode"))[1], "search", "", {
    list: "pos-items",
    onkeydown: (e) => {
      // C jumps to the quantity.
      if (e.key.toLowerCase() === "c" && !e.target.value) { e.preventDefault(); quantity.querySelector("input").select(); return; }
      if (e.key !== "Enter") return;
      e.preventDefault();
      add(e.target.value);
      e.target.value = "";
    },
  });
  quantity.querySelector("input").addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); search.querySelector("input").focus(); } });
  const setting = (name, label) => check(label, name, state[name], { onchange: (e) => { state[name] = e.target.checked; } });
  const warehouse = lookup("Gestiune implicită", "warehouse", places, state.warehouse);
  warehouse.addEventListener("change", (e) => { state.warehouse = Number(e.target.value); });
  const partner = lookup("Client implicit", "partner", customers, state.partner);
  partner.addEventListener("change", (e) => { state.partner = Number(e.target.value) || null; });
  // A sale is not recorded without its client.
  partner.classList.add("must");
  partner.querySelector("select").required = true;

  const record = button("Î_nregistrez vânzarea", async () => {
    if (!state.partner || !state.warehouse) return say("Alegeți gestiunea și clientul implicit", true);
    const made = await book("POST", "/pos/receipts", {
      date: newDate(), partner: state.partner, warehouse: state.warehouse, accumulate: state.accumulate,
      lines: state.lines.map((l) => ({ item: l.item, quantity: l.quantity, price: l.price })),
    });
    if (state.another) state.lines = [];
    state.last = made.document?.id ?? null;
    await reload();
    say(made.document ? `Ieșirea ${made.document.number} a fost creată, nevalidată` : "Bonul a fost pus în așteptare");
  }, { class: "main" });
  // It ends the sale, so it does not stand against the quantity as a button that adds would.
  record.classList.add("apart");

  // The receipts that wait, as the reference program shows them: how each was paid, and the articles of the
  // chosen one under them. A change is kept at once.
  const chosen = pending.find((r) => r.id === state.receipt) ?? pending.at(-1) ?? null;
  const keep = async (r, changed) => { await book("PUT", `/pos/receipts/${r.id}`, { tickets: r.tickets, card: r.card, ok: r.ok, ...changed }); await reload(); };
  const paidCell = (r, key, label) => small(`${label} bon ${r.number}`, Number(r[key]) ? short(r[key]) : "", { inputmode: "decimal", onchange: guarded((e) => keep(r, { [key]: typed(e.target.value.trim() || "0") })) });
  const itemOf = (l) => items.find((i) => i.id === l.item);
  const waiting = () => el("div", { class: "receipts" }, table(["Ok", "Nr. bon", "Data", "Total", "Numerar", "Tichete", "Card", "Tipărit"], pending.map((r) => [
    tickBox(`Ok bon ${r.number}`, r.ok, guarded((e) => keep(r, { ok: e.target.checked }))),
    button(String(r.number), async () => { state.receipt = r.id; await reload(); }, { "aria-pressed": String(r === chosen), title: "Arată articolele bonului" }),
    roDate(r.date), money(r.total), money(r.cash), paidCell(r, "tickets", "Tichete"), paidCell(r, "card", "Card"), r.printed ? "da" : ""])),
  el("h3", {}, `Articolele bonului ${chosen.number}`),
  table(["Articol", "UM", "Cantitate", "Preț cu TVA", "Valoare"], chosen.lines.map((l) => [itemOf(l)?.name ?? l.item, itemOf(l)?.unit ?? "", short(l.quantity), money(short(l.price, 2)), money((Number(l.quantity) * Number(l.price)).toFixed(2))])));
  draw();
  show(root, "Operare rapidă (vânzare la raft)",
    el("div", { class: "bar" }, warehouse, partner, setting("another", "Adaugă automat o ieșire nouă la înregistrare"), setting("accumulate", "Adun bonurile de casă într-o singură ieșire")),
    el("div", { class: "bar" }, byChoice(state, (label) => { search.firstChild.textContent = label; })),
    el("div", { class: "bar" }, search, quantity, record,
      button("Bon fiscal (fișier)", async () => {
        if (!state.last) return say("Înregistrați întâi un bon", true);
        const payment = await choosePayment(state.last);
        if (payment) await sendReceipt(state.last, payment);
      })),
    el("p", { class: "note" }, "Enter adaugă articolul; litera C trece la cantitate. „Înregistrez vânzarea” încheie vânzarea."),
    el("datalist", { id: "pos-items" }, ...items.map((i) => el("option", { value: i.code }, i.name))),
    totalLine, list,
    ...(pending.length ? [el("h2", {}, "Bonuri în așteptare"),
      waiting(),
      el("div", { class: "bar" },
        button("Tipărire bon fiscal...", async () => {
          const sent = await book("POST", `/pos/receipts/${chosen.id}/receipt`, {});
          if (!sent.written) download(sent.name, sent.text);
          await reload();
          say(sent.written ? `Bonul ${chosen.number} a fost trimis la casa de marcat` : `Fișierul ${sent.name} a fost salvat. Mutați-l în directorul programului casei de marcat.`);
        }),
        button("Înregistrare bonuri casă selectate în ieșiri", async () => {
          const ids = pending.filter((r) => r.ok).map((r) => r.id);
          if (!ids.length) return say("Bifați bonurile", true);
          const made = await book("POST", "/pos/posting", { ids, date: newDate() });
          await reload();
          say(`Ieșirea ${made.number} a fost creată din ${ids.length === 1 ? "un bon" : `${ids.length} bonuri`}, nevalidată`);
        }),
        button("Șterg bonurile bifate", async () => {
          const ticked = pending.filter((r) => r.ok);
          if (!ticked.length || !(await ask(`Ștergeți ${ticked.length === 1 ? `bonul ${ticked[0].number}` : `${ticked.length} bonuri`} fără să le înregistrați?`))) return;
          for (const r of ticked) await book("DELETE", `/pos/receipts/${r.id}`);
          await reload();
        }))] : []));
  search.querySelector("input").focus();
}

/* Z report */

async function zReport(root) {
  const [customers, warehouses] = await Promise.all(["/customers", "/warehouses"].map((p) => book("GET", p)));
  const reload = () => open("zReport");
  const collecting = customers.filter((c) => c.account?.startsWith("5"));
  const shops = warehouses.filter((w) => w.kind === "value");
  const body = el("tbody");
  // The daily report file of the register fills the form; the user checks and records it.
  const fromFile = el("input", { type: "file", accept: ".p7b,.p7m,.p7s,.xml", "aria-label": "Fișier de la casa de marcat", onchange: guarded(async (event) => {
    const [picked] = event.target.files;
    if (!picked) return;
    const z = await api("POST", `/api/companies/${app.firm.code}/z-files`, picked);
    form.querySelector("[name=number]").value = z.number;
    form.querySelector("[name=date]").value = z.date;
    form.querySelector("[name=receipts]").value = z.receipts;
    body.replaceChildren();
    const account = { 1: "5125", 3: "5311", 4: "5328", 6: "5328" };
    for (const row of z.rows) {
      addRow();
      const [client, rate, amount_] = [...body.lastChild.querySelectorAll("select, input")];
      client.value = String(collecting.find((c) => c.account.startsWith(account[row.tender] ?? "?"))?.id ?? "");
      rate.value = short(row.rate);
      amount_.value = row.total;
    }
    addUp();
    say(`Raport Z ${z.number}: ${z.receipts} bonuri, total ${money(z.total)}. ${z.tenders.map((t) => `${t.name}: ${money(t.total)}`).join(", ")}`);
  }) });
  const addRow = () => {
    const client = el("select", { "aria-label": "Încasare" }, el("option", { value: "" }, ""), ...collecting.map((c) => el("option", { value: c.id }, `${c.name} (${c.account})`)));
    const rate = small("Cota TVA", "21");
    const amount_ = small("Suma cu TVA", "", { inputmode: "decimal" });
    body.append(el("tr", {}, el("td", {}, client), el("td", {}, rate), el("td", {}, amount_)));
  };
  addRow();
  addRow();
  // The first row starts with a client, the others are for the other ways of paying.
  body.querySelector("select").value = String(collecting[0]?.id ?? "");
  // What will be recorded, to hold against the total of the report of the register.
  const total = el("p", { role: "status" });
  const addUp = () => {
    let sum = 0, without = 0;
    for (const tr of body.rows) {
      const [client, , amount_] = [...tr.querySelectorAll("select, input")];
      const bani = Math.round(Number(typed(amount_.value.trim())) * 100) || 0;
      if (client.value) sum += bani; else if (bani) without += 1;
    }
    total.replaceChildren(el("strong", {}, `Total raport Z: ${money((sum / 100).toFixed(2))} lei`),
      without ? el("span", { class: "bad" }, ` Rânduri cu sumă, dar fără încasare: ${without}. Alegeți încasarea.`) : "");
  };
  body.addEventListener("input", addUp);
  body.addEventListener("change", addUp);
  addUp();
  const form = el("form", { class: "form", id: "z-report" },
    field("Număr raport Z", "number", "", { required: true }), field("Data", "date", newDate(), { type: "date", required: true }), field("Nr. bonuri", "receipts", "", { type: "number", min: 1 }),
    choice("Fel vânzare", "kind", [["goods", "Vânzare de bunuri"], ["services", "Prestări de servicii"]], "goods"),
    shops.length ? lookup("Gestiune global-valorică", "warehouse", shops, null) : null);
  show(root, "Raport fiscal Z",
    el("p", { class: "note" }, "Creați întâi în Clienți câte un client pentru fiecare fel de încasare (numerar 5311, card 5125, tichete 5328). Fiecare primește o ieșire validată cu numărul raportului Z."),
    ...(collecting.length ? [] : [el("p", { class: "bad" }, "Nu există niciun client cu cont de clasa 5.")]),
    el("label", {}, "Import raport Z din fișierul casei de marcat (P7B, P7M, P7S, XML)", fileField(fromFile)),
    form,
    el("table", {}, el("thead", {}, el("tr", {}, ...["Încasare", "Cota TVA", "Suma cu TVA"].map((t) => el("th", { class: t === "Cota TVA" ? "" : "must" }, t)))), body),
    total,
    el("div", { class: "bar" }, button("Adaug rând", addRow), el("span", { class: "note" }, "Rândurile fără sumă sau fără încasare nu se înregistrează."),
      button("_Înregistrare", async () => {
        const v = values(form);
        const lines = [...body.rows].map((tr) => {
          const [client, rate, amount_] = [...tr.querySelectorAll("select, input")].map((i) => i.value.trim());
          return { partner: Number(client), rate: rate || "0", total: typed(amount_) };
        }).filter((l) => l.partner && Number(l.total));
        if (!lines.length) throw wrong(body.querySelector("select"), "Alegeți încasarea și scrieți suma cu TVA pe cel puțin un rând");
        const made = await book("POST", "/z-report", { date: v.date, number: v.number, kind: v.kind, warehouse: v.warehouse ? Number(v.warehouse) : null, receipts: Number(v.receipts) || null, lines });
        await reload();
        say([`Ieșiri create și validate: ${made.documents.length}`, ...made.warnings].join("\n"));
      }, { class: "main", form: "z-report" })));
}

/* Price labels */

// Key, title, printed at first; then where it stands: top, left, width, height (cm) and font size.
const elements = [["company", "Societate", true, 0.1, 0.2, 9.7, 0.4, 8], ["name", "Denumire", true, 0.55, 0.2, 9.7, 0.45, 10], ["code", "Cod", false, 1.05, 0.2, 3, 0.4, 8],
  ["unit", "UM", false, 1.05, 3.4, 1.6, 0.4, 8], ["notes", "Informații suplimentare", false, 1.05, 5.2, 4.7, 0.4, 8], ["caption", "Preț - text", true, 1.55, 0.2, 2.4, 0.9, 9],
  ["price", "Preț - sumă", true, 1.55, 2.8, 3, 0.9, 11], ["barcode", "Cod de bare", false, 1.5, 6.1, 3.8, 1.2, 8], ["text", "Explicație", false, 2.45, 0.2, 5.6, 0.4, 8], ["image", "Antet (imagine)", false, 0, 0.2, 9.7, 1, 9]];
const defaults = () => ({
  width: 10.15, height: 2.88, across: 2, decimals: 2, net: false, gross: false, text: "",
  elements: Object.fromEntries(elements.map(([key, , on, top, left, width, height, size]) => [key, { on, top, left, width, height, size, font: "Arial" }])),
});

/** The settings of the labels, also those saved when there was one price and no company. */
function labelSetup(value) {
  const kept = value ? JSON.parse(value) : {};
  // Settings saved before an element existed take its default.
  const setup = { ...defaults(), ...kept, elements: { ...defaults().elements, ...kept.elements } };
  if (kept.vat !== undefined && kept.net === undefined) {
    const price = setup.elements.price.on;
    [setup.net, setup.gross] = [price && !kept.vat, price && kept.vat];
    for (const key of ["company", "caption"]) if (!kept.elements?.[key]) setup.elements[key].on = false;
  }
  return setup;
}

// The code sets of EAN-13, as in the GS1 specification.
const ean = { L: ["0001101", "0011001", "0010011", "0111101", "0100011", "0110001", "0101111", "0111011", "0110111", "0001011"], parity: ["LLLLLL", "LLGLGG", "LLGGLG", "LLGGGL", "LGLLGG", "LGGLLG", "LGGGLL", "LGLGLG", "LGLGGL", "LGGLGL"] };
export function barcodeBars(code) {
  if (!/^\d{13}$/.test(code)) return null;
  const right = ean.L.map((bits) => [...bits].map((b) => (b === "1" ? "0" : "1")).join(""));
  const set = { L: ean.L, G: right.map((bits) => [...bits].reverse().join("")) };
  const digits = [...code].map(Number);
  const left = digits.slice(1, 7).map((d, i) => set[ean.parity[digits[0]][i]][d]).join("");
  const modules = `101${left}01010${digits.slice(7).map((d) => right[d]).join("")}101`;
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", `0 0 ${modules.length} 40`);
  svg.setAttribute("preserveAspectRatio", "none");
  svg.setAttribute("width", "100%");
  svg.setAttribute("height", "100%");
  [...modules].forEach((bit, x) => {
    if (bit !== "1") return;
    const bar = document.createElementNS("http://www.w3.org/2000/svg", "rect");
    for (const [key, value] of [["x", x], ["y", 0], ["width", 1], ["height", 40]]) bar.setAttribute(key, value);
    svg.append(bar);
  });
  return svg;
}

const headerImage = () => `/api/companies/${app.firm.code}/goods/images/label`;

/** One label. Positions are set through the style object, which the content policy allows. */
function label(item, setup, source) {
  const box = el("div", { class: "label" });
  Object.assign(box.style, { width: `${setup.width}cm`, height: `${setup.height}cm` });
  const prices = [[setup.net, "Preț", item.price], [setup.gross, "Preț cu TVA", item.price_with_vat]].filter(([wanted]) => wanted);
  const content = { company: app.firm.name, name: item.name, code: item.code, unit: item.unit, notes: item.notes, text: setup.text,
    caption: prices.map(([, title]) => title).join("\n"), price: prices.map(([, , value]) => `${(Number(value) || 0).toFixed(setup.decimals)} lei`).join("\n") };
  // The header picture goes under the texts.
  for (const [key] of [...elements].sort((a, b) => Number(b[0] === "image") - Number(a[0] === "image"))) {
    const e = setup.elements[key];
    if (!e?.on) continue;
    const node = key === "barcode" ? el("div", {}, barcodeBars(item.barcode) ?? item.barcode)
      : key === "image" ? el("div", {}, el("img", { src: source, alt: "", draggable: "false" }))
        : el("div", {}, content[key] ?? "");
    node.dataset.key = key;
    Object.assign(node.style, { position: "absolute", top: `${e.top}cm`, left: `${e.left}cm`, width: `${e.width}cm`, height: `${e.height}cm`, fontSize: `${e.size}pt`, fontFamily: e.font, overflow: "hidden", whiteSpace: "pre-line" });
    box.append(node);
  }
  return box;
}

async function labels(root) {
  const state = (app.labels ??= { tab: "items", all: false, group: "", copies: {}, ticked: new Set() });
  const [items, groups, saved] = await Promise.all(["/items", "/groups/items", `/screen-settings${query({ key: "labels" })}`].map((p) => book("GET", p)));
  const setup = labelSetup(saved.value);
  const reload = () => open("labels");
  if (state.picture) URL.revokeObjectURL(state.picture);
  state.picture = await picture(headerImage());
  // Opened from a purchase, it holds the articles of that purchase.
  const shown = items.filter((i) => (!state.only || state.only.has(i.id)) && (state.all || Number(i.price_with_vat)) && (!state.group || i.group === Number(state.group)));
  const printed = async () => {
    const chosen = shown.filter((i) => state.ticked.has(i.id));
    if (!chosen.length) return say("Bifați cel puțin un articol", true);
    const grid_ = el("div", { class: "labels" }, ...chosen.flatMap((i) => Array.from({ length: Math.min(state.copies[i.id] ?? 1, 500) }, () => label(i, setup, state.picture))));
    grid_.style.gridTemplateColumns = `repeat(${setup.across}, ${setup.width}cm)`;
    // The picture must be there before the sheet goes to the printer.
    await Promise.all([...grid_.querySelectorAll("img")].map((i) => i.decode().catch(() => {})));
    printSheet(grid_);
  };
  // Printing is not a third page: it is drawn as the command it is.
  const print_ = button("_Tipărire", printed, { class: "printer" });
  print_.prepend(icon("print"));
  const tabs = el("div", { class: "bar" }, ...[["items", "Articole"], ["setup", "Setări"]].map(([key, title]) => button(title, () => { state.tab = key; return reload(); }, { "aria-pressed": String(key === state.tab) })),
    print_);

  if (state.tab === "items") {
    const boxes = new Map(shown.map((i) => [i.id, tickBox(`Tipăresc ${i.name}`, state.ticked.has(i.id), (e) => (e.target.checked ? state.ticked.add(i.id) : state.ticked.delete(i.id)))]));
    const counts = new Map(shown.map((i) => [i.id, small(`Nr. etichete ${i.name}`, String(state.copies[i.id] ?? 1), { type: "number", min: "1", max: "500", onchange: (e) => { state.copies[i.id] = Number(e.target.value); } })]));
    show(root, "Etichete", tabs,
      el("div", { class: "bar" },
        check("Afișează și articole fără preț de vânzare", "all", state.all, { onchange: (e) => { state.all = e.target.checked; reload(); } }),
        choice("Grupa", "group", [["", "Toate"], ...groups.map((g) => [String(g.id), `${g.code} ${g.name}`])], state.group),
        field("Nr. etichete pentru toate cele bifate", "copies", "", { type: "number", min: "1", max: "500", onchange: (e) => {
          for (const id of state.ticked) { state.copies[id] = Number(e.target.value); if (counts.has(id)) counts.get(id).value = e.target.value; }
        } }),
        ...(state.only ? [button("Toate articolele", () => { delete state.only; return reload(); })] : []),
        button("Bifez tot", () => { for (const i of shown) state.ticked.add(i.id); return reload(); }),
        button("Debifez tot", () => { for (const i of shown) state.ticked.delete(i.id); return reload(); })),
      table(["Cod", "Denumire", "Informații suplimentare", "UM", "Cod bare", "P.V. (fără TVA)", "P.V. (cu TVA)", "Tipăresc", "Nr. etichete"],
        shown.map((i) => [i.code, i.name, i.notes, i.unit, i.barcode, money(short(i.price ?? "0", 2)), money(short(vatPrice(i), 2)), boxes.get(i.id), counts.get(i.id)])));
    root.querySelector("[name=group]").addEventListener("change", (e) => { state.group = e.target.value; reload(); });
    return;
  }

  const preview = el("div", { class: "preview" });
  const sizes = (key, value) => small(key, String(value), { type: "number", step: "0.1", min: "0" });
  const rows = elements.map(([key, title]) => {
    const e = setup.elements[key];
    return { key, on: tickBox(title, e.on), top: sizes(`${title} vertical`, e.top), left: sizes(`${title} orizontal`, e.left), width: sizes(`${title} lățime`, e.width), height: sizes(`${title} înălțime`, e.height), size: sizes(`${title} mărime font`, e.size), font: small(`${title} font`, e.font), title };
  });
  const form = el("form", { class: "form" },
    field("Lățime etichetă (cm)", "width", String(setup.width), { inputmode: "decimal" }), field("Înălțime etichetă (cm)", "height", String(setup.height), { inputmode: "decimal" }),
    field("Etichete pe un rând", "across", String(setup.across), { type: "number", min: "1", max: "10" }),
    choice("Zecimale preț", "decimals", [0, 1, 2, 3, 4].map((n) => [String(n), String(n)]), String(setup.decimals)),
    check("Prețul fără TVA", "net", setup.net), check("Prețul cu TVA", "gross", setup.gross), field("Explicație", "text", setup.text));
  const read = () => {
    const v = values(form);
    return {
      width: Number(typed(v.width)), height: Number(typed(v.height)), across: Number(v.across), decimals: Number(v.decimals), net: v.net, gross: v.gross, text: v.text,
      elements: Object.fromEntries(rows.map((r) => [r.key, { on: r.on.checked, top: Number(r.top.value), left: Number(r.left.value), width: Number(r.width.value), height: Number(r.height.value), size: Number(r.size.value), font: r.font.value }])),
    };
  };
  const draw = () => {
    const setup_ = read();
    const box = label(shown[0] ?? { name: "PRODUS", code: "00000001", unit: "BUC", notes: "", price: "10", price_with_vat: "12.10", barcode: "5940000000820" }, setup_, state.picture);
    for (const node of box.children) node.addEventListener("pointerdown", (event) => drag(event, box, node, setup_.width));
    preview.replaceChildren(box);
  };
  // A box moves with the mouse, or changes its size from its lower right corner.
  const drag = (event, box, node, width) => {
    event.preventDefault();
    const row = rows.find((r) => r.key === node.dataset.key);
    const perCm = box.getBoundingClientRect().width / width;
    const at = node.getBoundingClientRect();
    const resizing = event.clientX > at.right - 10 && event.clientY > at.bottom - 10;
    const [x, y] = [event.clientX, event.clientY];
    const [first, second] = resizing ? [row.width, row.height] : [row.left, row.top];
    const [a, b] = [Number(first.value), Number(second.value)];
    const moved = (e) => {
      first.value = Math.max(0, a + (e.clientX - x) / perCm).toFixed(1);
      second.value = Math.max(0, b + (e.clientY - y) / perCm).toFixed(1);
      Object.assign(node.style, resizing ? { width: `${first.value}cm`, height: `${second.value}cm` } : { left: `${first.value}cm`, top: `${second.value}cm` });
    };
    const done = () => {
      removeEventListener("pointermove", moved);
      removeEventListener("pointerup", done);
      draw();
    };
    addEventListener("pointermove", moved);
    addEventListener("pointerup", done);
  };
  const chosen = el("input", { type: "file", accept: "image/png,image/jpeg", "aria-label": "Imaginea de antet" });
  chosen.addEventListener("change", guarded(async () => {
    if (!chosen.files.length) return;
    await api("PUT", headerImage(), chosen.files[0]);
    state.picture = await picture(headerImage());
    rows.find((r) => r.key === "image").on.checked = true;
    draw();
    say("Imaginea a fost salvată");
  }));
  const editor = el("div", {}, form, el("div", { class: "bar" }, el("label", {}, "Imaginea de antet (PNG sau JPEG)", fileField(chosen)),
    button("Șterg imaginea", async () => { await api("DELETE", headerImage()); state.picture = null; draw(); })),
  table(["Element", "Afișat", "Vertical (cm)", "Orizontal (cm)", "Lățime", "Înălțime", "Font (pt)", "Font"],
    rows.map((r) => [r.title, r.on, r.top, r.left, r.width, r.height, r.size, r.font])),
  el("p", { class: "note" }, "Casetele din previzualizare se mută cu mouse-ul; colțul din dreapta jos le schimbă mărimea."));
  editor.addEventListener("input", draw);
  draw();
  show(root, "Etichete", tabs, editor, el("h2", {}, "Previzualizare"), preview,
    el("div", { class: "bar" }, button("_Salvez", async () => {
      await book("PUT", "/screen-settings/labels", { value: JSON.stringify(read()) });
      say("Setările etichetelor au fost salvate");
    }, { class: "main" })));
}

/* Settings of the cash register and of cash VAT */

const tenders = [["cash", "_Numerar", "Numerar"], ["card", "_Card", "Card"], ["mealtickets", "_Tichete de masă", "Tichete de masă"], ["voucher", "_Voucher", "Voucher"], ["credit", "C_redit", "Credit"]];

/**
 * How the customer pays, as the register must know it: one button for the whole receipt, or
 * the amounts of several ways, with the change. Nothing when the user gives up.
 */
export async function choosePayment(document_) {
  const total = Number((await book("GET", `/documents/${document_}`)).document.total);
  return new Promise((resolve) => {
    const answer = (value) => { dialog.close(); dialog.remove(); resolve(value); };
    const amounts = el("form", { class: "form" }, ...tenders.map(([value, , title]) => field(title, value, "", { inputmode: "decimal" })),
      el("label", {}, "Încasat", el("output", { name: "paid" })), el("label", {}, "Rest", el("output", { name: "change" })));
    const parts = () => tenders.map(([tender]) => ({ tender, amount: typed(amounts.querySelector(`[name="${tender}"]`).value.trim()) })).filter((p) => Number(p.amount));
    const sum = () => {
      const paid = parts().reduce((all, p) => all + Number(p.amount), 0);
      amounts.querySelector('output[name="paid"]').textContent = money(paid.toFixed(2));
      amounts.querySelector('output[name="change"]').textContent = money(Math.max(0, paid - total).toFixed(2));
    };
    const accept = () => (parts().length ? answer({ tender: "cash", payments: parts() }) : say("Completați sumele încasate", true));
    amounts.addEventListener("input", sum);
    amounts.addEventListener("submit", (e) => e.preventDefault());
    amounts.addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); accept(); } });
    const dialog = el("dialog", { class: "question payment-way", oncancel: (e) => { e.preventDefault(); answer(null); } },
      el("p", {}, `Cum plătește clientul? Total ${money(total.toFixed(2))}`),
      el("div", { class: "bar" }, ...tenders.map(([value, label]) => button(label, () => answer({ tender: value }))), button("Renunț", () => answer(null))),
      el("fieldset", {}, el("legend", {}, "Plată în mai multe feluri"), amounts, el("div", { class: "bar" }, button("Accept", accept))));
    dialog.addEventListener("keydown", (e) => {
      const key = dialog.querySelector(`[data-key="${CSS.escape(e.key.toLowerCase())}"]`);
      if (key) { e.preventDefault(); key.click(); }
    });
    document.body.append(dialog);
    dialog.showModal();
    sum();
  });
}

/** Sends the receipt to the interface program, or downloads its file. */
export async function sendReceipt(document_, payment) {
  const sent = await book("POST", `/documents/${document_}/receipt`, payment);
  if (!sent.written) {
    download(sent.name, sent.text);
    await book("POST", `/documents/${document_}/mark`, { mark: "receipt" });
    return say(`Fișierul ${sent.name} a fost salvat. Mutați-l în directorul programului casei de marcat.`);
  }
  // The interface program answers in a moment, when the folder of its answers is known.
  if (!(await ask(`Bonul ${sent.name} a fost trimis. Citesc răspunsul casei de marcat?`, true))) return;
  let answer;
  // Asked here again: the button of the receipt would send a second one.
  do answer = await book("POST", `/documents/${document_}/receipt-answer`, {});
  while (!answer.found && await ask("Programul casei de marcat nu a răspuns încă. Citesc din nou răspunsul?", true));
  if (!answer.found) return say("Programul casei de marcat nu a răspuns încă", true);
  if (!answer.ok) return say(`Casa de marcat a refuzat bonul: ${answer.error}`, true);
  const made = `Bon tipărit${answer.number ? ` nr. ${answer.number}` : ""}${answer.z ? `, raport Z ${answer.z}` : ""}`;
  say(answer.error ? `${made}. Atenție: ${answer.error}` : made, Boolean(answer.error));
}

/** The programs whose command file is written here, each with its kind of file. */
const PROGRAMS = [["fiscalnet", "FiscalNet", "fișier .txt"], ["fprint", "FiscalWire sau Fisco", "fișier .inp"], ["dxprint", "DxPrint", "fișier .inp"], ["succesm7", "SuccesM7DRV", "ONLINE_*.TXT"]];
const programName = (id) => PROGRAMS.find(([program]) => program === id)[1];

async function tradeSettings(root) {
  const [options, fiscal, suppliers] = await Promise.all(["/trade-options", "/fiscal-settings", "/suppliers"].map((p) => book("GET", p)));
  const boxes = suppliers.map((s) => tickBox(`TVA la încasare ${s.name}`, options.cash_vat_suppliers.includes(s.id)));
  const company = check("Societatea aplică TVA la încasare (TVA I se bifează la intrări și la ieșiri)", "cash_vat", options.cash_vat);
  const groups = fiscal.groups.map((g) => `${short(g.rate)}=${g.group}`).join(", ");
  const form = el("form", { class: "form" },
    choice("Programul casei de marcat", "protocol", PROGRAMS.map(([id, name, file]) => [id, `${name} (${file})`]), fiscal.protocol),
    field("Grupe de TVA pe casa de marcat (cotă=grupă)", "groups", groups),
    el("fieldset", {}, el("legend", {}, "Coduri de plată pe casa de marcat (gol: cele ale programului)"),
      ...tenders.map(([tender, , title]) => field(title, `code_${tender}`, fiscal.payments.find((p) => p.tender === tender)?.code ?? "", { inputmode: "numeric", size: "2" }))),
    field("Folderul urmărit de programul casei de marcat", "command_folder", fiscal.command_folder, { placeholder: "cale completă pe calculatorul cu LibreConta", title: "Cale completă pe calculatorul cu LibreConta. Gol: fișierul se descarcă" }),
    field("Folderul cu răspunsurile programului", "answer_folder", fiscal.answer_folder, { placeholder: "cale completă pe calculatorul cu LibreConta" }),
    field("SuccesM7DRV: numărul operatorului (1–10)", "operator", fiscal.operator),
    field("SuccesM7DRV: parola operatorului (1–6 cifre)", "password", fiscal.password, { type: "password", autocomplete: "new-password" }),
    check("Tipăresc clientul pe bon", "print_customer", fiscal.print_customer),
    field("Text tipărit pe bon", "text", fiscal.text, { maxlength: 200 }));
  // The operator is asked by one program only.
  const protocol = form.querySelector("[name=protocol]");
  const operated = () => { for (const name of ["operator", "password"]) form.querySelector(`[name=${name}]`).disabled = protocol.value !== "succesm7"; };
  protocol.addEventListener("change", operated);
  operated();
  show(root, "Setări comerciale",
    company,
    el("h2", {}, "Furnizori care aplică TVA la încasare"),
    table(["TVA I", "Furnizor"], suppliers.map((s, i) => [boxes[i], `${s.code} ${s.name}`])),
    el("h2", {}, "Casa de marcat"),
    el("p", { class: "note" }, "Programul nu comunică cu aparatul: generează fișierul de comenzi, pe care programul distribuitorului îl tipărește."),
    form,
    // The help on which program goes with which register stands after what is set.
    table(["Casa de marcat", "Programe care merg", "Observație"], fiscal.registers.map((r) => [r.register, r.programs.map(programName).join(", ") || "niciunul", r.note])),
    el("p", { class: "note" }, "DxPrint și FiscalWire se pornesc în modul rezident. SuccesM7DRV urmărește folderul în care este instalat și răspunde în același folder; la el, o cotă scutită de TVA este de obicei grupa 7."),
    el("div", { class: "bar" }, button("_Salvez", guarded(async () => {
      await book("PUT", "/trade-options", { cash_vat: company.querySelector("input").checked, cash_vat_suppliers: suppliers.filter((_, i) => boxes[i].checked).map((s) => s.id) });
      const v = values(form);
      const parsed = v.groups.split(",").map((pair) => pair.split("=").map((x) => x.trim())).filter((p) => p.length === 2).map(([rate, group]) => ({ rate: typed(rate), group: Number(group) }));
      const payments = tenders.filter(([tender]) => v[`code_${tender}`] !== "").map(([tender]) => ({ tender, code: Number(v[`code_${tender}`]) }));
      await book("PUT", "/fiscal-settings", { protocol: v.protocol, groups: parsed, payments, command_folder: v.command_folder, answer_folder: v.answer_folder, operator: Number(v.operator), password: v.password, print_customer: v.print_customer, text: v.text });
      say("Setările au fost salvate");
    }), { class: "main" })));
}

export const retail = { pos, zReport, labels, tradeSettings };
