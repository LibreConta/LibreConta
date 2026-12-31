// `Preluare stocuri inițiale`: one flat table with the stock of every warehouse from before
// the program, its start month, and one validation for all of it.
import { lockColumn } from "./icons.js";
import { docHead, openingTools, page, signatures } from "./goods.js";
import { chooseLot } from "./lots.js";
import { printSheet, sum, table as paper } from "./panel.js";
import { pick } from "./report.js";
import { serialWindow } from "./serials.js";
import { app, ask, book, button, decimal, el, field, grid, guarded, lookup, money, monthNames, monthTitle, open, quickSearch, say, short, show, summed, text, typed, values, must } from "./ui.js";

const number = (value) => Number(value.replace(/\s/g, "").replace(",", ".")) || 0;

/** `Luna de începere a folosirii programului`: a month and a year. */
function startMonth(month, changed, locked) {
  const year = Number(month.slice(0, 4));
  const months = el("select", { "aria-label": "Luna de începere", disabled: locked }, ...monthNames.map((name, at) => el("option", { value: String(at + 1).padStart(2, "0"), selected: at + 1 === Number(month.slice(5)) }, name)));
  const years = el("select", { "aria-label": "Anul de începere", disabled: locked }, ...Array.from({ length: 12 }, (_, at) => year - 6 + at).map((y) => el("option", { value: y, selected: y === year }, y)));
  // A setting of the company that stands apart from the filter of the table.
  const node = el("div", { class: "start-month" }, el("label", {}, "Luna de începere a folosirii programului", el("span", { class: "month-year" }, months, years)),
    el("span", { class: "note" }, "se alege înainte de preluare; după validare nu se mai schimbă"));
  node.addEventListener("change", guarded((e) => { e.stopPropagation(); return changed(`${years.value}-${months.value}`); }));
  return node;
}

export async function openingStock(root) {
  const [stock, warehouses, items, types] = await Promise.all(["/opening-stock", "/warehouses", "/items", "/item-types"].map((path) => book("GET", path)));
  const state = (app.opening ??= { type: "" });
  const holder = el("div", { class: "holder" });
  const reload = () => open("openingStock");
  const { lines } = stock;
  const drafts = lines.some((l) => !l.validated);
  // Until the first line is saved only this screen knows the month that was chosen.
  if (drafts || state.firm !== app.firm.code) state.month = stock.month;
  state.firm = app.firm.code;
  const places = warehouses.filter((w) => w.kind === "quantity");
  const typeOf = (id) => types.find((t) => t.code === items.find((i) => i.id === id)?.item_type);
  const stocked = items.filter((i) => !typeOf(i.id)?.unstocked);
  const used = types.filter((t) => lines.some((l) => l.item_type === t.code));
  if (!used.some((t) => t.code === state.type)) state.type = "";
  const rows = lines.filter((l) => !state.type || l.item_type === state.type);
  let current = rows.find((l) => l.id === state.line) ?? rows.find((l) => l.document === app.openingDocument) ?? rows.at(-1) ?? null;
  app.openingDocument = null;
  const selected = (work) => () => (current ? work(current) : say("Selectați o linie", true));
  const free = (work) => selected((l) => (l.validated ? say("Stocul este validat. Devalidați-l mai întâi", true) : work(l)));

  const edit = (line) => {
    const l = line ?? { warehouse: current?.warehouse ?? places[0]?.id, item: null, quantity: "", price: "", value: "", sale_price: "" };
    const kind = el("input", { name: "type", readonly: true, value: l.type_name ?? "" });
    const unit = el("input", { name: "unit", readonly: true, value: l.unit ?? "" });
    const form = el("form", { class: "form" },
      must(lookup("Gestiune", "warehouse", places, l.warehouse)), must(lookup("Articol", "item", stocked, l.item)),
      el("label", {}, "Tip", kind), el("label", {}, "UM", unit),
      field("Stoc inițial", "quantity", l.quantity && short(l.quantity), { inputmode: "decimal", required: true }),
      field("Preț achiziție", "price", l.price && short(l.price, 2), { inputmode: "decimal" }),
      field("Valoare stoc", "value", l.value, { inputmode: "decimal" }),
      field("Preț vânzare", "sale_price", Number(l.sale_price) ? short(l.sale_price, 2) : "", { inputmode: "decimal" }));
    const input = (name) => form.querySelector(`[name=${name}]`);
    input("value").title = "Se calculează din stoc și preț; o puteți corecta, iar prețul de achiziție se recalculează";
    input("item").addEventListener("change", () => {
      const item = items.find((i) => i.id === Number(input("item").value));
      kind.value = typeOf(item?.id)?.name ?? "";
      unit.value = item?.unit ?? "";
      input("sale_price").value = Number(item?.price_with_vat) ? short(item.price_with_vat, 2) : "";
    });
    for (const name of ["quantity", "price"]) {
      input(name).addEventListener("input", () => {
        const value = number(input("quantity").value) * number(input("price").value);
        input("value").value = value ? value.toFixed(2) : "";
      });
    }
    // A typed value gives the price back.
    input("value").addEventListener("input", () => {
      const quantity = number(input("quantity").value);
      if (quantity) input("price").value = short((Number(typed(input("value").value)) / quantity).toFixed(4), 2);
    });
    form.append(el("div", { class: "bar" }, button("_Salvez", async () => {
      const v = values(form);
      if (!v.warehouse) return say("Alegeți gestiunea", true);
      if (!v.item) return say("Alegeți articolul", true);
      if (!number(v.quantity)) return say("Completați cantitatea", true);
      state.line = await book(line ? "PUT" : "POST", `/opening-stock/lines${line ? `/${line.id}` : ""}`, {
        month: state.month, warehouse: Number(v.warehouse), item: Number(v.item), quantity: v.quantity, price: v.price || "0",
        value: v.value ? typed(v.value) : null, sale_price: v.sale_price || null,
      });
      await reload();
      say("Linia a fost salvată");
    }, { class: "main" }), button("_Renunț", () => holder.replaceChildren())));
    input("item").required = input("quantity").required = true;
    holder.replaceChildren(form);
    input(line ? "quantity" : "item").focus();
  };

  const total = (list, key) => sum(list, (l) => l[key]);
  const pieces = { title: "Stoc inițial", key: "quantity", num: true, show: (l) => short(l.quantity, 3), sort: (l) => Number(l.quantity) };
  const several = new Set(lines.map((l) => l.date)).size > 1;
  const table = grid([lockColumn, text("Gestiune", "warehouse_name"), text("Cod", "code"), text("Denumire", "name"), text("Tip", "type_name"), text("UM", "unit"), pieces,
    decimal("Preț achiziție", "price", 4), summed("Valoare stoc", (l) => l.value, (list) => total(list, "value")), decimal("Preț vânzare", "sale_price", 4),
    // A takeover from another program can hold stock of more than one month.
    ...(several ? [{ title: "Luna", show: (l) => monthTitle(l.date.slice(0, 7)), sort: (l) => l.date }] : [])], rows, {
    total: rows, selected: (l) => l.id === current?.id, onselect: (l) => { current = l; state.line = l.id; },
  });
  const print = () => {
    const head = ["Cod", "Denumire", "Tip", "UM", "Stoc inițial", "Preț achiziție", "Valoare stoc", "Preț vânzare"];
    printSheet(page(...docHead("Lista stocurilor inițiale", "", "", [`Luna de începere: ${monthTitle(state.month)}`]),
      ...[...new Set(rows.map((l) => l.warehouse_name))].flatMap((name) => {
        const list = rows.filter((l) => l.warehouse_name === name);
        return [el("h2", {}, name), paper(head, [...list.map((l) => [l.code, l.name, l.type_name, l.unit, short(l.quantity), money(l.price), money(l.value), money(l.sale_price)]),
          ["", "Total", "", "", "", "", money(total(list, "value")), ""]])];
      }),
      el("p", {}, el("b", {}, `Total general: ${money(total(rows, "value"))}`)), signatures([["Întocmit"], ["Gestionar"], ["Aprobat"]])));
  };
  const filter = pick("Filtru tip:", "type", "(toate tipurile)", used.map((t) => [t.code, t.name]), state.type);
  // Here the name of the list shows: nothing else says that it narrows the table.
  filter.querySelector(".sr").className = "";
  filter.classList.add("type-filter");
  filter.addEventListener("change", guarded(async (e) => { e.stopPropagation(); state.type = e.target.value; await reload(); }));
  const validated = lines.length > 0 && !drafts;
  show(root, "Preluare stocuri inițiale",
    el("div", { class: "bar" },
      button("_Adaug", () => edit(null)), button("_Modific", free(edit)),
      button("_Șterg", free(async (l) => {
        if (!(await ask(`Ștergeți ${l.name} din stocul inițial?`))) return;
        await book("DELETE", `/opening-stock/lines/${l.id}`);
        await reload();
      })),
      button("_Validez", async () => {
        const report = await book("POST", "/opening-stock/validation", {});
        await reload();
        say(report.warnings.length ? report.warnings.join("\n") : "Stocurile inițiale au fost validate");
      }, { disabled: !drafts }),
      button("_Devalidez", async () => {
        await book("POST", "/opening-stock/devalidation", {});
        await reload();
      }, { disabled: !lines.some((l) => l.validated) }),
      button("Tipărire", print, { disabled: !rows.length }),
      button("Serii", free(async (l) => {
        const saved = await book("GET", `/stock-documents/${l.document}/serials`);
        serialWindow(holder, { name: l.name, code: l.code, saved: saved[l.id] ?? [], path: `/stock-documents/${l.document}/lines/${l.id}/serials` });
      })),
      ...(app.options.lot_tracking ? [button("Lot", free(async (l) => {
        const { choices } = await book("GET", `/stock-documents/${l.document}/goods`);
        if (await chooseLot({ id: l.document, stock: true, incoming: true, line: l.id, item: l.item, name: l.name, chosen: choices[l.id] })) say("Lotul a fost salvat");
      }))] : []),
      ...openingTools(holder, () => state.month), quickSearch(() => table)),
    el("div", { class: "bar stay" }, startMonth(state.month, async (month) => {
      if (drafts) await book("PUT", "/opening-stock/month", { month });
      state.month = month;
      await reload();
    }, validated), filter),
    holder, table);
}
