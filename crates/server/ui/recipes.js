// The recipe window of an item and the printed recipes.
import { docHead, page } from "./goods.js";
import { printSheet, raw, table } from "./panel.js";
import { book, button, el, field, say, short, values, optionData } from "./ui.js";

/** One row of a recipe table: type, warehouse, article, code, unit, quantity. */
function rows(context, parts, component) {
  const { types, items, warehouses } = context;
  const body = el("tbody");
  const add = (line = {}) => {
    const item = items.find((i) => i.id === line[component ? "alternative" : "component"]);
    const pick = (label, name, options, value) => el("select", { "aria-label": label, name }, ...options.map(([v, t, record]) => el("option", { value: v, selected: v === value, ...optionData(record) }, t)));
    const used = [...new Set(parts.map((p) => p.item_type))];
    const type = pick("Tip", "type", [["", "Toate"], ...types.filter((t) => used.includes(t.code)).map((t) => [t.code, `${t.code} ${t.name}`])], item?.item_type ?? "");
    const place = pick("Gestiune descărcare", "warehouse", [["", ""], ...warehouses.filter((w) => w.kind === "quantity").map((w) => [String(w.id), `${w.code} ${w.name}`])], String(line.warehouse ?? ""));
    const chosen = pick("Denumire articol", component ? "alternative" : "component_item", [], "");
    chosen.required = true;
    const code = el("td", {}, item?.code ?? "");
    const unit = el("td", {}, item?.unit ?? "");
    const offered = () => {
      const value = chosen.value || String(item?.id ?? "");
      chosen.replaceChildren(el("option", { value: "" }, ""), ...parts.filter((p) => !type.value || p.item_type === type.value).map((p) => el("option", { value: p.id, ...optionData(p) }, p.name)));
      chosen.value = value;
    };
    offered();
    type.addEventListener("change", offered);
    chosen.addEventListener("change", () => {
      const found = items.find((i) => i.id === Number(chosen.value));
      code.textContent = found?.code ?? "";
      unit.textContent = found?.unit ?? "";
    });
    const quantity = el("input", { "aria-label": "Cantitate", name: "quantity", size: "8", inputmode: "decimal", required: true, value: line.quantity ? short(line.quantity) : "" });
    const row = el("tr", { class: component ? "other" : "part" });
    // An alternative says which component it stands for.
    const stands = component ? el("td", {}, pick("În locul", "component", [["", ""], ...parts.map((p) => [String(p.id), p.name, p])], String(line.component ?? ""))) : null;
    if (stands) stands.firstChild.required = true;
    row.append(...[stands, el("td", {}, type), el("td", {}, place), el("td", {}, chosen), code, unit, el("td", {}, quantity),
      el("td", {}, button(component ? "Elimin alternativa" : "Elimin", () => row.remove()))].filter(Boolean));
    body.append(row);
  };
  const head = [...(component ? ["În locul"] : []), "Tip", "Gestiune descărcare", "Denumire articol", "Cod", "UM", "Cantitate", ""];
  return { add, node: el("div", { class: "grid wide" }, el("table", {}, el("thead", {}, el("tr", {}, ...head.map((t) => el("th", { class: ["În locul", "Denumire articol", "Cantitate"].includes(t) ? "must" : "" }, t)))), body)), body };
}
/** The recipe window, open for every item, with its alternative articles. */
export async function editRecipe(product, holder, types, items) {
  const [card, warehouses] = await Promise.all([book("GET", `/items/${product.id}/recipe-card`), book("GET", "/warehouses")]);
  const parts = items.filter((i) => i.id !== product.id && types.find((t) => t.code === i.item_type && t.consumable && !t.unstocked));
  const context = { types, items, warehouses };
  const main = rows(context, parts, false);
  const others = rows(context, parts, true);
  card.lines.forEach(main.add);
  card.alternatives.forEach(others.add);
  const form = el("form", { class: "form" },
    field("Cantitate de raportare a descărcării de gestiune", "report", short(card.quantity), { inputmode: "decimal", required: true }),
    main.node, el("h2", { class: "wide" }, "Articole alternative"), others.node);
  form.append(el("div", { class: "bar" },
    button("Componentă _nouă", () => main.add()),
    button("Alternativă nouă", () => others.add()),
    button("_Salvez", async () => {
      const lines = [...main.body.rows].map(values);
      const alternatives = [...others.body.rows].map(values);
      if ([...lines.map((l) => l.component_item), ...alternatives.map((a) => a.alternative)].some((v) => !v)) return say("Completați articolul pe fiecare linie", true);
      await book("PUT", `/items/${product.id}/recipe-card`, {
        quantity: raw(values(form).report),
        lines: lines.map((l) => ({ component: Number(l.component_item), quantity: raw(l.quantity), warehouse: l.warehouse ? Number(l.warehouse) : null })),
        alternatives: alternatives.map((a) => ({ component: Number(a.component), alternative: Number(a.alternative), quantity: raw(a.quantity), warehouse: a.warehouse ? Number(a.warehouse) : null })),
      });
      holder.replaceChildren();
      say("Rețeta a fost salvată");
    }, { class: "main" }),
    button("Tipărire rețetă", () => printRecipes([product.id], items, warehouses)),
    button("Tipărire toate rețetele", () => printRecipes(null, items, warehouses)),
    button("_Renunț", () => holder.replaceChildren())));
  holder.replaceChildren(el("h2", {}, `Rețeta pentru ${product.name}`), form);
}

/** One page for each recipe: of the given items, or of all. */
async function printRecipes(ids, items, warehouses) {
  const cards = (await book("GET", "/goods/recipes")).filter((c) => !ids || ids.includes(c.item));
  if (!cards.length) return say("Nu există nicio rețetă salvată", true);
  const item = (id) => items.find((i) => i.id === id);
  const place = (id) => warehouses.find((w) => w.id === id)?.name ?? "";
  const listed = (lines, key) => table(["Cod", "Denumire", "UM", "Gestiune descărcare", "Cantitate"],
    lines.map((l) => [item(l[key])?.code, item(l[key])?.name, item(l[key])?.unit, place(l.warehouse), short(l.quantity)]));
  printSheet(...cards.map((card) => page(...docHead(`Rețeta: ${item(card.item)?.code} ${item(card.item)?.name}`, "", "",
    [`Cantitate de raportare: ${short(card.quantity)} ${item(card.item)?.unit}`]), listed(card.lines, "component"),
  card.alternatives.length ? el("h2", {}, "Articole alternative") : null,
  card.alternatives.length ? listed(card.alternatives, "alternative") : null)));
}
