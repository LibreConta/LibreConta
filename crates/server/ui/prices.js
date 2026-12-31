// The sale price changes of the warehouses kept at sale price: one list, one row for each
// article, each with its own minute.
import { docHead, page, signatures } from "./goods.js";
import { printSheet, sum, table } from "./panel.js";
import { priceTools } from "./stock-tools.js";
import { app, ask, book, button, date, el, entryGrid, field, flag, grid, iso, lookup, money, open, period, query, quickSearch, roDate, say, short, show, text, values, newDate, must } from "./ui.js";

const price = (value) => money(short(value, 4));
const amount = (title, key, read = money) => ({ title, num: true, show: (r) => read(r[key]), sort: (r) => Number(r[key]) });

// The minutes of a date are one paper, as the reference program prints them.
const sheet = (rows) => printSheet(page(...docHead("Proces verbal de schimbare a prețului", rows.length === 1 ? rows[0].number : "", rows[0].date),
  table(["Nr. int.", "Cod", "Denumire", "Stoc", "Preț vechi", "Preț nou", "Diferență valoare"], [
    ...rows.map((r) => [r.number, r.code, r.name, short(r.stock, 3), price(r.old), price(r.new), money(r.difference)]),
    ["", "", "Total", "", "", "", money(sum(rows, (r) => r.difference))]]),
  signatures([["Comisia"], ["Gestionar"], ["Aprobat"]])));

export async function priceChanges(root) {
  const [rows, items, warehouses] = await Promise.all([book("GET", `/goods/price-changes${query({ from: app.from, to: app.to })}`), book("GET", "/items"), book("GET", "/warehouses")]);
  const state = (app.stock.price ??= {});
  let current = rows.find((r) => r.id === state.id) ?? null;
  const holder = el("div");
  const reload = () => open("priceChanges");
  const selected = (work) => () => (current ? work(current) : say("Selectați un rând", true));
  const post = (id, step) => book("POST", `/stock-documents/${id}/${step}`, {});

  const edit = (row) => {
    const form = el("form", { class: "form" },
      field("Nr. int.", "number", row?.number ?? "", row ? {} : { placeholder: "automat" }),
      field("Data", "date", row?.date ?? newDate(), { type: "date", required: true }),
      must(lookup("Articol", "item", items, row?.item ?? null)),
      field("Preț vechi cu TVA", "old", row ? short(row.old, 2) : "", { readonly: true }),
      field("Preț nou cu TVA", "price", row ? short(row.new, 2) : "", { inputmode: "decimal", required: true }),
      field("Diferență de preț pe bucată", "difference", "", { readonly: true }));
    const input = (name) => form.querySelector(`[name=${name}]`);
    const difference = () => {
      const after = Number(input("price").value.replace(",", "."));
      input("difference").value = input("old").value && after ? (after - Number(input("old").value)).toFixed(2) : "";
    };
    input("item").addEventListener("change", () => {
      const item = items.find((i) => i.id === Number(input("item").value));
      input("old").value = item ? short(item.price_with_vat, 2) : "";
      difference();
    });
    input("price").addEventListener("input", difference);
    difference();
    input("item").required = true;
    form.append(el("div", { class: "bar" },
      button("_Salvez", async () => {
        const v = values(form);
        const header = { kind: "price", number: v.number, date: v.date, warehouse: null, target: null, item: null, quantity: "0", price: "0", notes: "" };
        const saved = await book(row ? "PUT" : "POST", row ? `/stock-documents/${row.id}` : "/stock-documents", header);
        try {
          await book(row ? "PUT" : "POST", `/stock-documents/${saved.id}/lines${row ? `/${row.line}` : ""}`, { item: Number(v.item), quantity: "0", price: v.price || "0" });
        } catch (error) {
          // A minute without its article is of no use.
          if (!row) await book("DELETE", `/stock-documents/${saved.id}`);
          throw error;
        }
        state.id = saved.id;
        await reload();
        say("Schimbarea de preț a fost salvată");
      }, { class: "main" }),
      button("_Renunț", () => holder.replaceChildren())));
    holder.replaceChildren(form);
    input("item").focus();
  };
  const every = (step, wanted, done) => async () => {
    const found = rows.filter(wanted);
    if (!found.length) return say("Nu există procese verbale de acest fel în listă", true);
    for (const r of found) await post(r.id, step);
    await reload();
    say(`${done}: ${found.length}`);
  };

  const one = [button("_Validez", selected(async (r) => {
    const report = await post(r.id, "validation");
    await reload();
    say(report.warnings.length ? report.warnings.join("\n") : "Validat");
  })), button("_Devalidez", selected(async (r) => {
    await post(r.id, "devalidation");
    await reload();
  }))];
  const all = [button("Validez toate", every("validation", (r) => !r.validated, "Validate"), { class: "gapped", disabled: !rows.some((r) => !r.validated) }),
    button("Devalidez toate", every("devalidation", (r) => r.validated, "Devalidate"), { disabled: !rows.some((r) => r.validated) })];
  // Each of the four is grey when it has nothing to act on.
  const update = () => {
    one[0].disabled = !current || current.validated;
    one[1].disabled = !current?.validated;
  };
  update();

  const grid_ = grid([text("Nr. int.", "number"), date("Data", "date"), text("Cod", "code"), text("Denumire", "name"),
    amount("Stoc", "stock", (v) => short(v, 3)), amount("Preț vechi cu TVA", "old", price), amount("Preț nou cu TVA", "new", price),
    { ...amount("Diferență valoare", "difference"), total: (all) => money(sum(all, (r) => r.difference)) }, flag("Validat", "validated")], rows, {
    total: rows,
    selected: (r) => r.id === current?.id,
    onselect: (r) => {
      current = r;
      state.id = r.id;
      holder.replaceChildren();
      update();
    },
  });
  show(root, "Schimbare preț de vânzare", period(reload),
    el("div", { class: "bar" },
      button("_Adaug", () => edit(null)),
      button("_Modific", selected((r) => (r.validated ? say("Devalidați întâi procesul verbal", true) : edit(r)))),
      button("_Șterg", selected(async (r) => {
        if (!(await ask(`Ștergeți procesul verbal ${r.number} (${r.name})?`))) return;
        await book("DELETE", `/stock-documents/${r.id}`);
        await reload();
      })),
      ...one, ...all,
      button("N._C.", selected(async (r) => {
        const entries = await book("GET", `/stock-documents/${r.id}/entries`);
        holder.replaceChildren(el("h2", {}, "Nota contabilă (se înregistrează la închiderea lunii)"), entryGrid(entries));
      })),
      button("Tipărire", selected((r) => sheet([r]))),
      button("Tipărire din aceeași dată", selected((r) => sheet(rows.filter((other) => other.date === r.date)))),
      button("Etichete...", () => open("labels")),
      quickSearch(() => grid_)),
    ...priceTools({ kind: "price", holder, warehouses }),
    holder, grid_,
    el("p", { class: "note" }, `Perioada ${roDate(app.from)} - ${roDate(app.to)}. Un articol are un singur preț într-o zi. Prețul nou trece în Articole la validare.`));
}
