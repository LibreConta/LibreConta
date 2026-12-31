// Fixed assets: the list, the operations with the depreciation plan and the register.
import { docHead, page, signatures } from "./goods.js";
import { printSheet, sum as total, table } from "./panel.js";
import { lockColumn } from "./icons.js";
import { importWindow } from "./people.js";
import { amount, app, ask, book, button, cents, check, choice, date, el, entryGrid, field, grid, guarded, idOrNull, iso, lookup, money, monthTitle, open, query, quickSearch, roDate, say, show, text, today, typed, until, values, flag, newDate } from "./ui.js";

const methods = [["linear", "Liniară"], ["accelerated", "Accelerată"]];
const eventKinds = [["modernization", "Modernizare"], ["revaluation_gross", "Reevaluare brută"], ["revaluation_net", "Reevaluare netă"], ["sale", "Vânzare"], ["scrapping", "Casare"], ["suspension", "Suspendare"], ["reactivation", "Reactivare"]];
/** The title of the value that an operation of this kind takes. */
const valueTitle = (kind) => (kind.startsWith("revaluation") ? "Valoare (justă)" : kind === "sale" ? "Valoare vânzare" : "Valoare");
const tabs = [["list", "Lista imobilizărilor"], ["operations", "Modernizări / Reevaluări / Suspendări / Casări / Vânzări / Plan amortizare"], ["register", "Registrul imobilizărilor"]];
const labelOf = (list, key) => list.find(([k]) => k === key)?.[1] ?? "";
const sum = (title, key, rows) => amount(title, (r) => r[key], rows && (() => (rows.reduce((s, r) => s + cents(r[key]), 0) / 100).toFixed(2)));
// Whole numbers stand first, by their value, then the other texts.
const inventoryNumber = { title: "Nr. inv.", key: "number", show: (r) => r.number, sort: (r) => (/^\d+$/.test(r.number) ? r.number.padStart(16, "0") : `~${r.number}`) };
const number = (title, key) => ({ title, num: true, show: (r) => r[key], sort: (r) => r[key] });
const planGrid = (lines) => grid([{ title: "Nr.", num: true, show: (l) => lines.indexOf(l) + 1, sort: (l) => lines.indexOf(l) }, { title: "Luna / An", show: (l) => monthTitle(l.month), sort: (l) => l.month }, sum("Amortizare", "amount", lines), sum("Valoare rămasă", "remaining")], lines, { total: lines });

/** The editable table of classes (`Clase...`). */
async function classTable(slot) {
  const rows = await book("GET", "/asset-classes");
  const form = el("form", { class: "form" }, field("Cod", "code", "", { required: true }), field("Denumire", "name", "", { required: true }), field("Durata (ani)", "years", "", { inputmode: "numeric" }));
  let chosen = null;
  const fill = (c) => {
    chosen = c;
    for (const key of ["code", "name", "years"]) form.querySelector(`[name=${key}]`).value = c[key] ?? "";
  };
  form.append(el("div", { class: "bar" },
    button("_Salvez", async () => {
      const v = values(form);
      await book("PUT", "/asset-classes", { code: v.code, name: v.name, years: v.years ? Number(v.years) : null });
      await classTable(slot);
      say("Clasa a fost salvată");
    }, { class: "main" }),
    button("Șterg clasa", async () => {
      if (!chosen || !(await ask(`Ștergeți clasa ${chosen.code}?`))) return;
      await book("DELETE", `/asset-classes/${encodeURIComponent(chosen.code)}`);
      await classTable(slot);
    }),
    button("_Renunț", () => slot.replaceChildren())));
  const table = grid([text("Cod", "code"), text("Denumire", "name"), { title: "Durata (ani)", num: true, show: (c) => c.years ?? "" }], rows, { onselect: fill });
  slot.replaceChildren(el("h2", {}, "Clase de imobilizări (HG 2139/2004)"), el("div", { class: "bar" }, quickSearch(() => table)), form, table);
}

/** The card of an asset, or the report of its acceptance. Printing gives only the sheet. */
async function assetSheet(slot, a, acceptance, warehouses) {
  const [recorded, plan] = await Promise.all([`/assets/${a.id}/events`, `/assets/${a.id}/plan`].map((path) => book("GET", path)));
  const events = recorded.filter((e) => e.validated);
  const table = (heads, rows) => el("table", {}, el("thead", {}, el("tr", {}, ...heads.map((h) => el("th", {}, h)))),
    el("tbody", {}, ...rows.map((cells) => el("tr", {}, ...cells.map((c) => el("td", {}, String(c)))))));
  const facts = [["Societatea", app.firm.name], ["Nr. inventar", a.number], ["Denumire", a.name], ["Document", a.document], ["Cod de clasificare", a.class],
    ["Data intrării", roDate(a.date)], ["Valoare de intrare", money(a.value)], ["Durata (luni)", a.months], ["Metoda de amortizare", labelOf(methods, a.method)],
    ["Cont", a.account], ["Cont amortizare", a.depreciation_account], ["Gestiune", warehouses.find((w) => w.id === a.warehouse)?.name ?? ""], ["Amortizare lunară", money(a.monthly)]];
  if (!acceptance) {
    const modernized = total(events.filter((e) => e.kind === "modernization"), (e) => e.amount);
    facts.push(["Valoare modernizări", money(modernized)], ["Valoare de inventar", money(a.inventory)], ["Amortizare înregistrată", money(a.recorded)], ["Valoare rămasă", money(a.remaining)],
      ["Data amortizării complete", plan.length ? monthTitle(plan.at(-1).month) : ""]);
  }
  slot.replaceChildren(el("div", { class: "printout" },
    el("h2", {}, acceptance ? "Proces verbal de recepție" : "Fișa mijlocului fix"),
    table(["Element", "Valoare"], facts),
    acceptance
      ? el("p", { class: "signatures" }, "Comisia de recepție: ____________   ____________   ____________      Gestionar: ____________")
      : table(["Data", "Operație", "Document", "Valoare", "Explicație"], events.map((e) => [roDate(e.date), labelOf(eventKinds, e.kind), e.document, Number(e.amount) ? money(e.amount) : "", e.note]))),
    el("div", { class: "bar" }, button("_Tipărire", () => print()), button("_Renunț", () => slot.replaceChildren())));
}

async function list(content) {
  const [rows, classes, warehouses] = await Promise.all(["/assets", "/asset-classes", "/warehouses"].map((path) => book("GET", path)));
  let selected = rows.find((a) => a.id === app.assetId) ?? null;
  const holder = el("div");
  const chosen = (work) => () => (selected ? work(selected) : say("Selectați o imobilizare", true));
  const edit = async (a) => {
    // The proposal of a new asset can be typed over with any text.
    const proposed = a.id ? "" : await book("GET", `/asset-number${query({ date: newDate() })}`);
    const usable = classes.filter((c) => c.years !== null);
    const form = el("form", { class: "form" },
      field("Nr. inv.", "number", a.number ?? proposed, { maxlength: "16" }),
      field("Denumire", "name", a.name ?? ""),
      field("Nr. document", "document", a.document ?? ""),
      lookup("Gestiune", "warehouse", warehouses, a.warehouse),
      choice("Cod clasă", "class", [["", ""], ...usable.map((c) => [c.code, `${c.code} ${c.name}`.slice(0, 90)])], a.class ?? ""),
      field("Data intrare", "date", a.date ?? newDate(), { type: "date", required: true }),
      field("Valoare intrare", "value", a.value ?? "", { inputmode: "decimal" }),
      field("Durata (luni)", "months", a.months ?? "", { inputmode: "numeric" }),
      choice("Tip amortizare", "method", methods, a.method ?? "linear"),
      field("Val. rămasă (goală: cea calculată)", "remaining", "", { inputmode: "decimal", placeholder: a.remaining ?? "" }),
      field("Durată rămasă (goală: cea calculată)", "remaining_months", "", { inputmode: "numeric", placeholder: a.remaining_months ?? "" }),
      field("Cont", "account", a.account ?? "", { list: "account-list" }),
      field("Cont amortizare", "depreciation_account", a.depreciation_account ?? "", { list: "account-list" }),
      field("Cont cheltuială", "expense_account", a.expense_account ?? "6811", { list: "account-list" }),
      check("Necorp. (imobilizare necorporală)", "intangible", Boolean(a.intangible)));
    const input = (name) => form.querySelector(`[name=${name}]`);
    // The list of the catalogue opens as the code or the name is typed.
    Object.assign(input("class").dataset, { example: "ex. 2.2.9.", help: "Scrieți codul sau denumirea și alegeți din listă (F4 o deschide). Clasa completează durata și conturile" });
    // Choosing a class sets the shortest life of the class and the accounts of its group.
    input("class").addEventListener("change", async () => {
      const code = input("class").value;
      if (!code) return;
      const defaults = await book("GET", `/asset-classes/${encodeURIComponent(code)}`);
      input("months").value = defaults.months;
      for (const name of ["account", "depreciation_account", "expense_account"]) if (defaults[name]) input(name).value = defaults[name];
    });
    form.append(el("div", { class: "bar" }, button("_Salvez", async () => {
      const v = values(form);
      const saved = await book(a.id ? "PUT" : "POST", a.id ? `/assets/${a.id}` : "/assets", {
        // Left as proposed, it is given again when the asset is saved.
        number: v.number === proposed ? "" : v.number, name: v.name, document: v.document, warehouse: idOrNull(v.warehouse), class: v.class, date: v.date || null,
        value: typed(v.value), months: Number(v.months || 0), method: v.method,
        remaining: v.remaining ? typed(v.remaining) : null, remaining_months: v.remaining_months ? Number(v.remaining_months) : null,
        account: v.account || null, depreciation_account: v.depreciation_account || null, expense_account: v.expense_account || null,
        intangible: v.intangible,
      });
      app.assetId = saved.id;
      // The next line of the same purchase, when "Validez" brought more than one.
      if (a.draft) app.assetDraft = a.draft;
      await open("assets");
      say(`Salvat: ${saved.number} ${saved.name}`);
    }, { class: "main" }), button("_Renunț", () => holder.replaceChildren())));
    holder.replaceChildren(form);
    input("name").focus();
  };
  const table = grid([inventoryNumber, text("Denumire", "name"), text("Nr. document", "document"),
    { title: "Gestiune", show: (a) => warehouses.find((w) => w.id === a.warehouse)?.name ?? "" }, text("Cod clasă", "class"),
    date("Data intrare", "date"), sum("Valoare intrare", "value"), number("Durata (luni)", "months"),
    { title: "Tip amortizare", show: (a) => labelOf(methods, a.method) },
    // In bold when the typed value is not the computed one.
    { ...sum("Val. rămasă", "remaining"), show: (a) => (a.hand_edited ? el("strong", { title: "Modificată manual" }, money(a.remaining)) : money(a.remaining)) },
    number("Durată rămasă", "remaining_months"), flag("Necorp.", "intangible"),
    sum("Amort. lunară", "monthly"), sum("Amort. înreg.", "recorded"),
    // Shown only when something changed the value of an asset.
    ...(rows.some((a) => a.inventory !== a.value) ? [sum("Valoare inventar", "inventory")] : []),
    text("Cont", "account"), text("Cont amortizare", "depreciation_account"),
    text("Cont cheltuială", "expense_account")], rows.filter((a) => !app.assetDue || Number(a.monthly)), { selected: (a) => a.id === app.assetId, onselect: (a) => { selected = a; app.assetId = a.id; } });
  content.replaceChildren(
    el("div", { class: "bar" },
      button("_Adaug", () => edit({})),
      button("_Modific", chosen(edit)),
      button("_Șterg", chosen(async (a) => {
        if (!(await ask(`Ștergeți ${a.number} ${a.name}?`))) return;
        await book("DELETE", `/assets/${a.id}`);
        await open("assets");
      })),
      button("_Clase", () => classTable(holder)),
      button("Import", () => importWindow(holder, "/assets/import", "denumire; cod_clasa; data; valoare; nr_inv; durata_luni; document; val_ramasa; durata_ramasa; cont; cont_amortizare; cont_cheltuiala", () => open("assets"))),
      button("_Fișa", chosen((a) => assetSheet(holder, a, false, warehouses))),
      button("Rec_epție", chosen((a) => assetSheet(holder, a, true, warehouses))),
      check("Imobilizări ce urmează a fi amortizate", "due", Boolean(app.assetDue), { onchange: guarded(async (e) => {
        e.stopPropagation();
        app.assetDue = e.target.checked;
        await open("assets");
      }) }),
      quickSearch(() => table)),
    holder, table);
  const [line, ...next] = app.assetDraft ?? [];
  app.assetDraft = null;
  if (line) edit({ ...line, draft: next });
}

/** The report of a disposal or of a revaluation, ready to print. */
function eventReport(a, e) {
  const facts = [["Societatea", app.firm.name], ["Nr. inventar", a.number], ["Denumire", a.name], ["Cod de clasificare", a.class], ["Data intrării", roDate(a.date)],
    ["Valoare de intrare", money(a.value)], ["Valoare de inventar", money(a.inventory)], ["Amortizare înregistrată", money(a.recorded)], ["Operația", labelOf(eventKinds, e.kind)],
    ["Data", roDate(e.date)], ["Document", e.document], ...(Number(e.amount) ? [[valueTitle(e.kind), money(e.amount)]] : []), ["Explicație", e.note]];
  return el("div", { class: "printout" }, el("h2", {}, e.kind.startsWith("revaluation") ? "Proces verbal de reevaluare" : "Proces verbal de scoatere din funcțiune"),
    el("table", {}, el("tbody", {}, ...facts.map(([k, v]) => el("tr", {}, el("td", {}, k), el("td", {}, String(v)))))),
    el("p", { class: "signatures" }, "Comisia: ____________   ____________   ____________      Administrator: ____________"),
    el("div", { class: "bar" }, button("Tipărire", () => print())));
}

async function operations(content) {
  const rows = await book("GET", "/assets");
  const current = rows.find((a) => a.id === app.assetId) ?? rows[0];
  if (!current) return content.replaceChildren(el("p", { class: "note" }, "Nu există imobilizări."));
  app.assetId = current.id;
  const events = await book("GET", `/assets/${current.id}/events`);
  const holder = el("div");
  const below = el("div");
  let selected = null;
  const picker = lookup("Imobilizare", "asset", rows.map((a) => ({ id: a.id, code: a.number, name: a.name })), current.id);
  picker.addEventListener("change", async (e) => {
    app.assetId = Number(e.target.value) || current.id;
    await open("assets");
  });
  const add = async () => {
    const purchases = await book("GET", "/asset-purchases");
    const value = field("Valoare", "amount", "", { inputmode: "decimal" });
    const number = field("Nr. doc.", "document");
    const form = el("form", { class: "form" }, choice("Tip operație", "kind", eventKinds, "modernization"),
      field("Data", "date", app.closing ? `${app.closing.month}-01` : iso(today), { type: "date", required: true }), number,
      value, field("Luni în plus", "months", "", { inputmode: "numeric" }),
      field("Explicație", "note"),
      el("datalist", { id: "purchase-list" }, ...purchases.map((p) => el("option", { value: p.number }, `${roDate(p.date)} ${p.supplier}`))));
    // A modernization names one of the purchases; the other operations name their own act.
    const byKind = () => {
      const kind = form.querySelector("[name=kind]").value;
      value.firstChild.textContent = valueTitle(kind);
      // These kinds take no value.
      value.hidden = ["suspension", "reactivation", "scrapping"].includes(kind);
      if (value.hidden) value.querySelector("input").value = "";
      // A sale can be recorded at no value; the other values are what the operation is about.
      value.querySelector("input").required = kind === "modernization" || kind.startsWith("revaluation");
      // A modernization names its purchase.
      number.querySelector("input").required = kind === "modernization";
      if (kind === "modernization") number.querySelector("input").setAttribute("list", "purchase-list");
      else number.querySelector("input").removeAttribute("list");
    };
    form.querySelector("[name=kind]").addEventListener("change", byKind);
    byKind();
    form.append(el("div", { class: "bar" }, button("_Salvez", async () => {
      const v = values(form);
      await book("POST", `/assets/${current.id}/events`, { ...v, amount: typed(v.amount), months: Number(v.months || 0) });
      await open("assets");
      say("Operația a fost salvată");
    }, { class: "main" }), button("_Renunț", () => holder.replaceChildren())));
    holder.replaceChildren(form);
  };
  const plan = async (path, title) => below.replaceChildren(el("h2", {}, title), planGrid(await book("GET", path)));
  content.replaceChildren(
    el("div", { class: "bar" }, picker,
      button("_Adaug operație", add),
      // As the reference program, an operation counts only once it is validated.
      ...[["Validez", "POST"], ["Devalidez", "DELETE"]].map(([label, method]) => button(label, async () => {
        if (!selected) return say("Selectați o operație", true);
        await book(method, `/assets/${current.id}/events/${selected.id}/validation`);
        await open("assets");
      })),
      button("Șterg operația", async () => {
        if (!selected) return say("Selectați o operație", true);
        await book("DELETE", `/assets/${current.id}/events/${selected.id}`);
        await open("assets");
      }),
      button("Notă de scoatere din evidență", async () => {
        if (!selected) return say("Selectați casarea sau vânzarea", true);
        const made = await book("POST", `/assets/${current.id}/events/${selected.id}/entries`, {});
        below.replaceChildren(el("h2", {}, "Nota contabilă"), entryGrid(made));
      }),
      button("Proces verbal (casare, reevaluare)", () => {
        if (!selected || !["scrapping", "sale", "revaluation_gross", "revaluation_net"].includes(selected.kind)) return say("Selectați o casare, o vânzare sau o reevaluare", true);
        below.replaceChildren(eventReport(current, selected));
      }),
      button("_Plan amortizare", () => plan(`/assets/${current.id}/plan`, `Plan amortizare: ${current.name}`)),
      button("Plan pe societate", () => plan("/depreciation-plan", "Plan amortizare: societate"))),
    holder,
    el("p", { class: "note" }, "Operația are efect după validare, din luna următoare datei (suspendarea, din luna ei). Factura de vânzare se operează la Ieșiri. Reevaluarea se înregistrează la validare (105, 755, 655)."),
    grid([lockColumn, { title: "Tip operație", show: (e) => labelOf(eventKinds, e.kind) }, date("Data", "date"), text("Nr. doc.", "document"),
      // One column holds the value of every kind; its title names those that are listed.
      sum([...new Set(events.filter((e) => Number(e.amount)).map((e) => valueTitle(e.kind)))].join(" / ") || "Valoare", "amount"),
      { title: "Luni în plus", num: true, show: (e) => e.months || "" }, text("Explicație", "note")], events, { remember: (e) => { selected = e; } }),
    below);
}

/** `Registru...`: the assets by account with their totals, then the whole total. */
function printRegister(rows) {
  const head = ["Nr. inv.", "Denumire", "Data intrării", "Număr document", "Clasa", "Valoare intrare", "Durata (luni)", "Valoare modernizări", "Valoare de inventar", "Amortizare", "Val. rămasă"];
  const figures = ["entry", "modernized", "value", "recorded", "remaining"];
  const totals = (name, list) => {
    const [entry, modernized, value, recorded, remaining] = figures.map((key) => money(total(list, (r) => r[key])));
    return ["", name, "", "", "", entry, "", modernized, value, recorded, remaining];
  };
  const line = (r) => [r.number, r.name, roDate(r.date), r.document, r.class, money(r.entry), r.months, money(r.modernized), money(r.value), money(r.recorded), money(r.remaining)];
  const groups = [...new Set(rows.map((r) => r.account))].sort().map((account) => [account, rows.filter((r) => r.account === account)]);
  printSheet(page(...docHead("Registrul imobilizărilor", "", "", [`La data ${roDate(app.registerDate)}`]),
    ...groups.flatMap(([account, list]) => [el("h2", {}, `${account} ${app.accounts.find((a) => a.symbol === account)?.name ?? ""}`),
      table(head, [...list.map(line), totals("Total", list)])]),
    table(head, [totals("Total general", rows)]),
    signatures([["Întocmit"]])));
}

const registerStates = [["active", "Active"], ["gone", "Ieșite"], ["", "Toate"]];
const registerKinds = [["", "Toate tipurile"], ["corporal", "Corporale"], ["intangible", "Necorporale"]];

async function register(content) {
  app.registerDate ||= until();
  const state = (app.registerFilter ??= { state: "active", kind: "", warehouse: "", class: "", account: "" });
  const [all, warehouses] = await Promise.all([book("GET", `/asset-register${query({ date: app.registerDate })}`), book("GET", "/warehouses")]);
  const rows = all.filter((r) => (!state.state || (state.state === "gone") === Boolean(r.gone))
    && (!state.kind || (state.kind === "intangible") === r.intangible)
    && (!state.warehouse || String(r.warehouse) === state.warehouse)
    && r.class.startsWith(state.class) && r.account.startsWith(state.account));
  const warehouseName = (id) => warehouses.find((w) => w.id === id)?.name ?? "";
  const table = grid([inventoryNumber, text("Denumire", "name"), text("Nr. document", "document"),
    { title: "Gestiune", show: (r) => warehouseName(r.warehouse) }, text("Cod clasă", "class"), date("Data intrare", "date"),
    sum("Valoare intrare", "entry", rows), number("Durata (luni)", "months"), sum("Valoare modernizări", "modernized", rows), sum("Valoare de inventar", "value", rows),
    { title: "Tip amortizare", show: (r) => labelOf(methods, r.method) }, sum("Amort. lunară", "monthly", rows), sum("Amortizare cumulată", "recorded", rows),
    number("Durată rămasă", "months_left"), sum("Valoare rămasă", "remaining", rows), text("Cont", "account"), text("Cont amortizare", "depreciation_account"),
    { title: "Data ieșirii", show: (r) => (r.gone ? roDate(r.gone) : ""), sort: (r) => r.gone ?? "" }],
  rows, { total: rows });
  const filters = el("div", { class: "bar" }, field("La data", "date", app.registerDate, { type: "date" }),
    choice("Stare", "state", registerStates, state.state), choice("Tip", "kind", registerKinds, state.kind),
    field("Cod clasă (început)", "class", state.class),
    choice("Gestiune", "warehouse", [["", "Toate gestiunile"], ...warehouses.map((w) => [String(w.id), w.name])], state.warehouse),
    field("Cont", "account", state.account, { list: "account-list" }),
    button("_Registru...", () => printRegister(rows)), quickSearch(() => table));
  filters.addEventListener("change", guarded(async (e) => {
    const { name, value } = e.target;
    if (name === "date") app.registerDate = value || app.registerDate;
    else if (name in state) state[name] = value.trim();
    else return;
    await open("assets");
  }));
  const left = rows.filter((r) => !r.gone);
  content.replaceChildren(filters,
    rows.some((r) => r.hand_edited) ? el("p", { class: "note" }, "Există imobilizări cu valoarea rămasă modificată manual (îngroșată în listă): registrul lunilor anterioare poate fi inexact.") : "",
    el("p", { class: "note" }, `Registrul imobilizărilor la ${roDate(app.registerDate)}, ${rows.length} poziții, ${money(total(left, (r) => r.remaining))} lei rămași.`),
    table);
}

async function assets(root) {
  const tab = app.assetTab ?? "list";
  const content = el("div");
  await { list, operations, register }[tab](content);
  // The parts of the page stand in the window itself, where the frame puts them in their places.
  show(root, "Imobilizări", el("div", { class: "bar" }, ...tabs.map(([key, label]) => button(label, async () => {
    app.assetTab = key;
    await open("assets");
  }, { "aria-pressed": String(key === tab) }))), ...content.childNodes);
}

export const assetScreens = { assets };
