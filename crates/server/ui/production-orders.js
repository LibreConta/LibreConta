// `Comenzi de producție`: with variable production, what is to be made stands in a table of its
// own beside the production notes that hand it over.
import { docHead, loadDocument, page, signatures } from "./goods.js";
import { printSheet, sum, table } from "./panel.js";
import { app, ask, book, button, check, date, decimal, el, field, grid, guarded, iso, lookup, money, newDate, query, roDate, say, short, summed, text, today, values, must } from "./ui.js";

const total = (rows, key) => sum(rows, (r) => r[key]);
const amountOf = (title, key) => summed(title, (r) => r[key], (rows) => total(rows, key));
const pieces = (title, key) => ({ title, key, num: true, show: (r) => short(r[key], 3), sort: (r) => Number(r[key]) });

/** The order on paper: what is to be made and everything that was handed over so far. */
async function printOrder(order, context) {
  const item = context.items.find((i) => i.id === order.item);
  const notes = await Promise.all(order.documents.map(loadDocument));
  const spent = (n) => sum([...n.lines, ...n.costs], (l) => l.value);
  const place = (id) => context.warehouses.find((w) => w.id === id)?.name ?? "";
  printSheet(page(...docHead("Comandă de producție", order.number, order.date, [order.notes && `Explicații: ${order.notes}`, order.closed && `Închisă la ${roDate(order.closed)}`]),
    table(["Cod", "Produs", "UM", "Cantitate", "Preț prestabilit", "Valoare", "Cantitate predată", "Valoare predată", "Consumuri"],
      [[item?.code, item?.name, item?.unit, short(order.quantity), money(order.price), money(order.value), short(order.handed), money(order.handed_value), money(order.consumed)]]),
    el("h2", {}, "Predări"),
    table(["Nr. doc.", "Data", "Gestiune", "Cantitate", "Preț prestabilit", "Valoare", "Consumuri", "Validat"],
      [...notes.map((n) => [n.number, roDate(n.date), place(n.warehouse), short(n.quantity), money(n.price), money(n.value), money(spent(n)), n.validated ? "da" : "nu"]),
        ["Total", "", "", "", "", money(total(notes, "value")), money(sum(notes, spent)), ""]]),
    signatures([["Întocmit"], ["Aprobat"]])));
}

/**
 * The orders of the interval, for the screen of the production. Gives nothing when the company
 * has neither the variable production nor an order. `products` are the articles to choose from.
 */
export async function productionOrders({ state, items, products, warehouses, holder, reload }) {
  const { orders, notes } = await book("GET", `/production-orders${query({ from: app.from, to: app.to })}`);
  if (!app.options.variable_production && !orders.length) return null;
  let current = orders.find((o) => o.id === state.order) ?? orders.at(-1) ?? null;
  state.order = current?.id;
  const itemOf = (id) => items.find((i) => i.id === id);
  const selected = (work) => () => (current ? work(current) : say("Selectați o comandă de producție", true));

  const edit = (order) => {
    const o = order ?? { number: "", date: newDate(), item: null, quantity: "", price: "0.0000", notes: "" };
    const form = el("form", { class: "form" },
      field("Nr. comandă", "number", o.number, { placeholder: "automat", maxlength: "30" }),
      field("Data", "date", o.date, { type: "date", required: true }),
      must(lookup("Articol", "item", products, o.item)),
      field("Cantitate", "quantity", o.quantity && short(o.quantity), { inputmode: "decimal", required: true }),
      field("Preț prestabilit", "price", Number(o.price) ? short(o.price, 2) : "", { inputmode: "decimal" }),
      field("Explicație", "notes", o.notes),
      el("div", { class: "bar" }, button("_Salvez", async () => {
        const v = values(form);
        if (!v.item) return say("Alegeți articolul", true);
        if (!v.quantity) return say("Completați cantitatea", true);
        const saved = await book(order ? "PUT" : "POST", `/production-orders${order ? `/${order.id}` : ""}`,
          { number: v.number, date: v.date, item: Number(v.item), quantity: v.quantity, price: v.price || "0", notes: v.notes });
        state.order = saved.id;
        await reload();
        say(`Comanda de producție ${saved.number} a fost salvată`);
      }, { class: "main" }), button("_Renunț", () => holder.replaceChildren())));
    holder.replaceChildren(form);
    form.querySelector("[name=number]").focus();
  };

  const buttons = {
    add: button("Adaug comandă", () => edit(null)),
    change: button("Modific comanda", selected(edit)),
    remove: button("Șterg comanda", selected(async (o) => {
      const open = o.documents.length;
      if (!(await ask(`Ștergeți comanda de producție ${o.number}${open ? `, cu bonurile ei nevalidate (${open})` : ""}?`))) return;
      await book("DELETE", `/production-orders/${o.id}`);
      await reload();
    })),
    close: button("Închid comanda", selected(async (o) => {
      if (o.closed) await book("DELETE", `/production-orders/${o.id}/closing`);
      else await book("POST", `/production-orders/${o.id}/closing`, { date: newDate() });
      await reload();
      say(`Comanda de producție ${o.number} ${o.closed ? "este din nou deschisă" : "a fost închisă"}`);
    })),
    print: button("Tipărire comandă", selected((o) => printOrder(o, { items, warehouses }))),
  };
  // Their place says what they close and print; only read aloud they need the word.
  const named = (node, word, rest) => node.replaceChildren(word, el("span", { class: "sr" }, ` ${rest}`));
  named(buttons.print, "Tipărire", "comandă");
  const update = () => {
    const closed = Boolean(current?.closed);
    buttons.change.disabled = buttons.remove.disabled = !current || closed;
    buttons.close.disabled = buttons.print.disabled = !current;
    named(buttons.close, closed ? "Redeschid" : "Închid", "comanda");
  };
  const only = check("Numai predările comenzii curente", "only_order", state.onlyOrder, {
    onchange: guarded(async (e) => { e.stopPropagation(); state.onlyOrder = e.target.checked; await reload(); }),
  });
  const list = grid([text("Nr. comandă", "number"), date("Data", "date"), { title: "Denumire", show: (o) => itemOf(o.item)?.name ?? "" },
    pieces("Cantitate", "quantity"), decimal("Preț prestabilit", "price", 4), amountOf("Valoare", "value"), amountOf("Valoare predată", "handed_value"), amountOf("Consumuri", "consumed"),
    pieces("Cantitate predată", "handed"), text("Explicație", "notes"), { title: "Închisă", show: (o) => (o.closed ? roDate(o.closed) : ""), sort: (o) => o.closed ?? "" }], orders, {
    aside: true, total: orders,
    selected: (o) => o.id === current?.id,
    rowClass: (o) => (o.closed ? "detail" : ""),
    onselect: guarded(async (order) => {
      if (order.id === current?.id) return;
      current = order;
      state.order = order.id;
      update();
      if (state.onlyOrder) await reload();
    }),
  });
  update();
  return {
    /** The number of the order of a production note. */
    numberOf: (note) => notes[note.id]?.[1] ?? "",
    shown: (rows) => (state.onlyOrder ? rows.filter((r) => current && notes[r.id]?.[0] === current.id) : rows),
    /** The orders that still take hand-overs, for the form of a new one, and the chosen one. */
    open: orders.filter((o) => !o.closed),
    current: () => (current && !current.closed ? current : null),
    beside: (table_) => el("div", { class: "planned" },
      el("div", { class: "orders" }, el("div", { class: "bar stay" }, ...Object.values(buttons)), list),
      el("div", { class: "notes" }, el("div", { class: "bar stay" }, only), table_)),
  };
}
