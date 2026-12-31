// Lots: the table "Descărcare manuală" with what a line takes from each lot or receipt, the
// lot of what comes in, and the window with the lots of an article.
import { panel } from "./common.js";
import { table } from "./panel.js";
import { app, ask, book, button, el, field, grid, guarded, iso, money, query, roDate, say, short, text, today, values } from "./ui.js";

/** Whether lines name a lot or a receipt at all. */
export const choosesStock = () => app.options.lot_tracking || app.settings.stock_method === "manual";

/** The lots of a line in a cell or on paper: `A7`, or `A7: 5, B2: 3`. */
export function lotsText(chosen) {
  if (!chosen?.parts?.length) return chosen?.lot ?? "";
  const sums = new Map();
  for (const p of chosen.parts) if (p.lot) sums.set(p.lot, (sums.get(p.lot) ?? 0) + Number(p.quantity));
  return [...sums].map(([lot, quantity]) => `${lot}: ${short(quantity.toFixed(3))}`).join(", ");
}

/** The same for the column "Lot / intrare", where receipts without a lot count too. */
export function chosenText(chosen) {
  const loose = chosen?.parts?.filter((p) => !p.lot).length ?? 0;
  const named = lotsText(chosen);
  if (loose) return [named, loose === 1 ? "o intrare fără lot" : `${loose} intrări fără lot`].filter(Boolean).join(", ");
  return named || (chosen?.receipt ? "aleasă" : "");
}

/** The details of a lot, as fields of its window. */
const detailFields = (lot = {}) => [
  field("Zile alertă", "alert_days", lot.alert_days ?? 0, { type: "number", min: "0", step: "1" }),
  field("Explicație (apare pe factură)", "notes", lot.notes ?? "", { maxlength: "200" }),
  field("Data fabricației", "made", lot.made ?? "", { type: "date" }),
];
const typedDetails = (v) => ({ alert_days: Math.trunc(Number(v.alert_days)) || 0, notes: v.notes, made: v.made || null });
const dayOf = (day) => (day ? roDate(day) : "");

/**
 * A dialog that answers whether the user went through with it: `fill(done)` gives its content
 * and calls `done(true)` or `done(false)`.
 */
function asking(title, fill) {
  return new Promise((resolve) => {
    let answer = false;
    const done = (value) => { answer = value; dialog.close(); };
    const dialog = panel(title, ...fill(done));
    dialog.classList.add("broad");
    dialog.addEventListener("close", () => resolve(answer));
    dialog.querySelector("[data-first]")?.focus();
  });
}

const units = (typed) => Math.round(Number(String(typed).trim().replace(",", ".") || "0") * 1000);
const pieces = (count) => short((count / 1000).toFixed(3), 3);

/**
 * "Descărcare manuală" for one line: `from` gives its lots and receipts, `to` takes what the
 * user wants of each. Answers false when the user gave up.
 */
async function dischargeDialog(from, to) {
  const d = await book("GET", from);
  if (!d.rows.length) {
    say(`${d.name}: nu există nimic în stoc din care să se descarce`, true);
    return false;
  }
  const wanted = units(d.quantity);
  return asking("Descărcare manuală", (done) => {
    const inputs = d.rows.map((r, at) => el("input", {
      "aria-label": `Cantitate descărcată ${r.number || at + 1} ${r.lot}`.trim(), inputmode: "decimal", size: "9", class: "num",
      value: short(d.chosen ? r.taken : r.proposed, 3), "data-first": at === 0,
    }));
    const boxes = d.rows.map((r, at) => el("input", { type: "checkbox", "aria-label": `Integral ${r.number || at + 1} ${r.lot}`.trim() }));
    const sums = el("div", { class: "sums" });
    const expiry = el("p", { class: "note" });
    const taken = () => inputs.reduce((all, i) => all + units(i.value), 0);
    const update = () => {
      for (const [at, r] of d.rows.entries()) boxes[at].checked = units(inputs[at].value) === units(r.left);
      const sum = taken();
      sums.replaceChildren(...[["Cantitate descărcată", sum], ["Cantitate de descărcat", wanted], ["Cantitate rămasă", wanted - sum]].map(([label, value]) =>
        el("span", { class: label === "Cantitate rămasă" && value ? "bad" : "" }, `${label}: `, el("b", {}, Number.isFinite(value) ? pieces(value) : "?"), " ")));
    };
    const put = (shares) => {
      for (const [at, count] of shares.entries()) inputs[at].value = pieces(count);
      update();
    };
    // By the date of the receipts, whatever the lots are.
    const oldest = () => {
      let left = wanted;
      return d.rows.map((r) => {
        const part = Math.min(left, units(r.left));
        left -= part;
        return part;
      });
    };
    const accept = async () => {
      const typed = d.rows.map((r, at) => ({ r, count: units(inputs[at].value) }));
      const wrong = typed.find(({ count, r }) => !Number.isFinite(count) || count < 0 || count > units(r.left));
      if (wrong) return say(`${wrong.r.number || wrong.r.lot}: cantitatea descărcată trebuie să fie între 0 și ${short(wrong.r.left, 3)}`, true);
      await book("PUT", to, {
        parts: typed.filter(({ count }) => count > 0).map(({ r, count }) => ({ lot: r.lot, receipt: r.receipt, quantity: (count / 1000).toFixed(3) })),
      });
      return done(true);
    };
    for (const [at, input] of inputs.entries()) {
      const r = d.rows[at];
      input.addEventListener("input", update);
      input.addEventListener("focus", () => {
        expiry.textContent = r.expiry ? `Lotul ${r.lot} ${r.expiry < d.date ? "a expirat" : "expiră"} la ${roDate(r.expiry)}` : "";
      });
      input.addEventListener("keydown", (e) => {
        if (e.key !== "Enter") return;
        e.preventDefault();
        if (inputs[at + 1]) inputs[at + 1].focus();
        else accept_.focus();
      });
      boxes[at].addEventListener("change", () => {
        const others = taken() - units(input.value);
        input.value = boxes[at].checked ? pieces(Math.max(0, Math.min(units(r.left), wanted - others))) : "0";
        update();
      });
    }
    const accept_ = button("_Accept", accept, { class: "main" });
    const rows = table(["Nr. doc.", "Data", "Explicație", "Lot", "Expiră la", "Preț", "Cant. intrată", "Cant. rămasă", "Cant. descărcată", "Integral"],
      d.rows.map((r, at) => [r.number, roDate(r.date), r.explanation, r.lot, r.expiry ? el("span", { class: r.expiry < d.date ? "bad" : "" }, roDate(r.expiry)) : "",
        money(Number(r.price).toFixed(4)), short(r.received, 3), short(r.left, 3), inputs[at], boxes[at]]));
    rows.classList.add("discharge");
    update();
    return [
      el("p", {}, el("b", {}, d.name), ` | Cod: ${d.code} | UM: ${d.unit} | Gestiune: ${d.warehouse}`),
      rows, expiry, sums,
      el("div", { class: "bar" },
        button("_FIFO", async () => { put(oldest()); await accept(); }, { title: "Descarcă întâi intrările cele mai vechi și acceptă" }),
        button("_Propunere", () => put(d.rows.map((r) => units(r.proposed))), { title: "Întâi lotul care expiră primul, apoi după metoda de descărcare a societății" }),
        accept_, button("_Renunț", () => done(false))),
    ];
  });
}

/** The lot of a line that brings pieces in: a new one or one of the article. */
async function lotDialog(item, name, to, chosen = {}) {
  const lots = await book("GET", `/goods/lots${query({ item })}`);
  return asking(`Lot ${name}`, (done) => {
    const form = el("form", { class: "form" });
    const known = () => lots.find((l) => l.code === values(form).lot);
    const show = (lot) => {
      const list = el("datalist", { id: "lot-list" }, ...lots.map((l) => el("option", { value: l.code }, dayOf(l.expiry))));
      const code = field("Cod lot", "lot", lot.code ?? "", { list: "lot-list", "data-first": true });
      // The date of a lot that has one is changed in the window of the article.
      form.replaceChildren(code, list, field("Expiră la", "expiry", lot.expiry ?? "", { type: "date", readonly: Boolean(lot.id && lot.expiry) }), ...detailFields(lot));
      code.querySelector("input").addEventListener("change", () => {
        const found = known();
        if (found) show(found);
      });
    };
    show(lots.find((l) => l.code === chosen.lot) ?? { code: chosen.lot, expiry: chosen.expiry });
    form.addEventListener("submit", (e) => e.preventDefault());
    return [form,
      lots.length ? table(["Cod lot", "Expiră la", "Zile alertă", "Explicație", "Data fabricației", ""], lots.map((l) => [l.code, dayOf(l.expiry), l.alert_days || "", l.notes, dayOf(l.made),
        button("Aleg", () => show(l), { "aria-label": `Aleg lotul ${l.code}` })])) : null,
      el("div", { class: "bar" },
        button("_Salvez", async () => {
          const v = values(form);
          if (!v.lot) return say("Completați codul lotului", true);
          await book("PUT", to, { lot: v.lot, expiry: v.expiry || null, details: typedDetails(v) });
          return done(true);
        }, { class: "main" }),
        button("_Renunț", () => done(false)))].filter(Boolean);
  });
}

/** The routes of one line. Line 0 is the product of a stock document. */
function routes(document_, stock, line) {
  const base = stock ? `/stock-documents/${document_}` : `/documents/${document_}`;
  return { from: `${base}/lines/${line}/discharge`, to: line ? `${base}/lines/${line}/stock-choice` : `${base}/product-lot` };
}

/** The choice of the lot of a line that comes in, or of the lots and receipts that it takes from. */
export function chooseLot({ id, stock, line, item, name, incoming, chosen }) {
  const { from, to } = routes(id, stock, line);
  return incoming ? lotDialog(item, name, to, chosen) : dischargeDialog(from, to);
}

/**
 * What a document needs before it can be validated: the lot of every article that comes in
 * without one, and the table of each line that has not said from where it takes. Answers
 * false when the user gave up one of them.
 */
export async function chooseBefore(id, stock = false) {
  if (!choosesStock()) return true;
  const open = await book("GET", `/${stock ? "stock-documents" : "documents"}/${id}/open-discharges`);
  for (const line of open) {
    if (!(await chooseLot({ id, stock, ...line }))) {
      say(`Documentul nu a fost validat. ${line.incoming ? "Lipsește lotul" : "Descărcarea nu s-a făcut"}: ${line.name}`, true);
      return false;
    }
  }
  return true;
}

/** The window "Loturi" of an article. */
export async function lotsWindow(item) {
  const path = `/goods/lots${query({ item: item.id })}`;
  let lots = await book("GET", path);
  let current = null;
  const list = el("div");
  const form = el("form", { class: "form" });
  form.addEventListener("submit", (e) => e.preventDefault());
  const edit = (lot) => {
    current = lot;
    form.replaceChildren(field("Cod lot", "code", lot.code ?? "", { required: true }), field("Expiră la", "expiry", lot.expiry ?? "", { type: "date" }), ...detailFields(lot));
  };
  const show = () => list.replaceChildren(grid([text("Cod lot", "code"), { title: "Expiră la", show: (l) => dayOf(l.expiry), sort: (l) => l.expiry ?? "9999" },
    { title: "Zile alertă", num: true, show: (l) => l.alert_days || "" }, text("Explicație (apare pe factură)", "notes"),
    { title: "Data fabricației", show: (l) => dayOf(l.made), sort: (l) => l.made ?? "" }], lots,
  { onselect: guarded(edit), rowClass: (l) => (l.expiry && l.expiry < iso(today) ? "direct" : "") }));
  const again = async (message) => {
    lots = await book("GET", path);
    show();
    edit({});
    say(message);
  };
  show();
  edit({});
  const dialog = panel(`Loturi ${item.name} (${item.code})`, list, form, el("div", { class: "bar" },
    button("_Adaug", () => { edit({}); form.querySelector("input").focus(); }),
    button("_Salvez", async () => {
      const v = values(form);
      await book("PUT", "/goods/lots", { id: current.id ?? 0, item: item.id, code: v.code, expiry: v.expiry || null, ...typedDetails(v) });
      await again("Lotul a fost salvat");
    }, { class: "main" }),
    button("_Șterg", async () => {
      if (!current.id) return say("Selectați un lot", true);
      if (!(await ask(`Ștergeți lotul ${current.code}?`))) return undefined;
      await book("DELETE", `/goods/lots/${current.id}`);
      return again("Lotul a fost șters");
    }),
    button("_Ieșire", () => dialog.close())));
  dialog.classList.add("broad");
}
