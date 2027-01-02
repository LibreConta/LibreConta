// Other contracts, yearly declarations, payment orders, REGES and the employee file.
import { fileField } from "./file-field.js";
import { allowed, amount, app, ask, book, button, cents, check, choice, counted, date, el, entryGrid, field, grid, guarded, iso, money, monthTitle, open, query, roDate, say, short, show, text, today, typed, values, withHeaders, flag, newDate } from "./ui.js";
import { api } from "./auth.js";
import { declarationButtons } from "./files.js";
import { declaration710 } from "./d100.js";
import { declaration101 } from "./d101.js";
import { orderSheets, taxOrderWindow } from "./tax-orders.js";
import { download, made } from "./tax.js";
import { icon } from "./icons.js";
import { printSheet, tabBar } from "./panel.js";
import { banks, sheet as printTable, xlsxText } from "./staff.js";

export const otherContracts = [["day_labourer", "Zilier"], ["copyright", "Drepturi de autor"], ["lease", "Arendă"], ["sports", "Activitate sportivă"], ["association", "Asociere cu o persoană juridică"]];
export const d205Kinds = [["04", "Activități independente"], ["08", "Dividende"], ["09", "Dobânzi"], ["11", "Lichidare"], ["12", "Premii"], ["16", "Alte surse"],
  ["18", "Jocuri de noroc"], ["25", "Aur de investiții"], ["26", "Titluri, peste 365 de zile"], ["27", "Titluri, sub 365 de zile"], ["28", "Bacșiș"], ["29", "Chirii (fără arendă)"], ["30", "Dezmembrăminte"]];

/** What a supplier who is a person earns: the program withholds the tax at validation. */
const withheldKinds = [["waste_metal", "Venit deșeuri - metale"], ["waste", "Venit deșeuri"], ["lease", "Venit din arendă"], ["prize", "Venit din premii"], ["dividend", "Dividende"], ["tips", "Bacșiș"],
  ["rent", "Venit din chirii"], ["other10", "Venit din alte surse 10%"], ["other16", "Venit din alte surse 16%"]];
const replaced = ["08", "12", "16", "28", "29"];

/** The list `Tip impozit`. A code of declaration 205 only names the income, and its tax is
    booked by hand; one that a type replaces stays for the supplier who has it. */
export function taxKinds(own) {
  const byHand = d205Kinds.filter(([k]) => k === own || !replaced.includes(k)).map(([k, l]) => [k, `${k} ${l}, impozit înregistrat manual`]);
  const known = [["", ""], ...withheldKinds, ...byHand];
  return known.some(([k]) => k === own) ? known : [...known, [own, `${own}: alegeți tipul`]];
}

/** The two tabs of `State salarii`. */
export const payrollTabs = (active) => tabBar([["payroll", "Permanenți / Alte categorii asimilate salariilor"], ["incomes", "Zilieri / Drepturi de autor / Arendă / Sportivi"]], active, (key) => open(key));

const labelOf = (list, key) => list.find(([k]) => k === key)?.[1] ?? key;
const sum = (title, key, rows) => amount(title, (r) => r[key], rows && (() => (rows.reduce((s, r) => s + cents(r[key]), 0) / 100).toFixed(2)));
const num = (title, key) => ({ title, num: true, show: (r) => r[key] || "", sort: (r) => r[key] });
const main = (label, work) => button(label, work, { class: "main" });
const cancel = (slot) => button("_Renunț", () => slot.replaceChildren());
const lei = (value) => (value ? typed(value) : "0.00");
const blankable = (value) => (cents(value ?? "0") ? short(value) : "");
const month = () => app.closing?.month ?? iso(today).slice(0, 7);

/** A table made for printing. */
const sheet = (heads, rows) => el("table", {}, el("thead", {}, el("tr", {}, ...heads.map((h) => el("th", {}, h)))),
  el("tbody", {}, ...rows.map((cells) => el("tr", {}, ...cells.map((c) => el("td", {}, String(c)))))));

/** A form in `slot` with save and cancel. */
function form(slot, title, fields, save) {
  const node = el("form", { class: "form" }, ...fields);
  node.append(el("div", { class: "bar" }, main("_Salvez", () => save(values(node))), cancel(slot)));
  slot.replaceChildren(el("h2", {}, title), node);
  node.querySelector("input, select, textarea")?.focus();
  return node;
}

/** A list with add, change and delete over a resource of the server. `from` lists more than the resource holds.
 * `names` are those of the three buttons, where the window has other ones called so. */
async function records(slot, { title, path, from = path, columns, fields, read, blank, filter = () => true, names = ["Adaug", "Modific", "Șterg"] }) {
  const rows = (await book("GET", from)).filter(filter);
  const holder = el("div");
  let selected = null;
  const again = () => records(slot, { title, path, from, columns, fields, read, blank, filter, names });
  const edit = (record) => form(holder, title, fields(record), async (v) => {
    await book(record.id ? "PUT" : "POST", record.id ? `${path}/${record.id}` : path, read(v));
    await again();
    say("Salvat");
  });
  const chosen = (work) => () => (selected ? work(selected) : say("Selectați o linie", true));
  slot.replaceChildren(el("h2", {}, title), el("div", { class: "bar" }, button(names[0], () => edit(blank())), button(names[1], chosen(edit)),
    button(names[2], chosen(async (r) => {
      if (!await ask("Ștergeți linia selectată?")) return;
      await book("DELETE", `${path}/${r.id}`);
      await again();
    }))), holder, grid(columns, rows, { remember: (r) => { selected = r; } }));
}

// ---------------------------------------------------------------- Other contracts

const basesOf = { copyright: ["cas_base", "cass_base"], association: ["cass_base"], lease: ["cass_base"], sports: ["cas_base"] };
const baseLabels = { cas_base: "Baza CAS reținută (dacă o prevede contractul)", cass_base: "Baza CASS reținută (dacă o prevede contractul)" };

/** The columns of the register: those of a day labourer, or those of the other contracts. */
const registerColumns = (labourer, rows) => [date("Data", "date"),
  ...(labourer ? [num("Ore lucrate", "hours"), { title: "Brut/oră", num: true, show: (r) => (r.hourly ? money(r.hourly) : r.hours ? money((cents(r.gross) / r.hours / 100).toFixed(2)) : "") }] : []),
  sum("Brut", "gross", rows), { title: "Net", num: true, show: (r) => (r.net === null ? "" : money(r.net)), sort: (r) => cents(r.net ?? "0") },
  ...(labourer ? [text("Locul desfășurării activității", "place")] : []), text("Explicație", "note")];

/** The fields of one entry. Hours and pay by the hour give the gross amount, and the other way round. */
function entryFields(kind, r) {
  const day = field("Data", "date", r.date, { type: "date", required: true });
  const gross = field("Brut", "gross", blankable(r.gross), { inputmode: "decimal", required: true });
  if (kind !== "day_labourer") return [day, gross, field("Explicație", "note", r.note), ...basesOf[kind].map((key) => field(key === "cas_base" ? "Baza CAS" : "Baza CASS", key, blankable(r[key]), { inputmode: "decimal", title: baseLabels[key], size: 9 }))];
  const hours = field("Ore lucrate", "hours", r.hours || "", { inputmode: "numeric", required: true });
  const hourly = field("Brut/oră", "hourly", r.hourly ? short(r.hourly) : "", { inputmode: "decimal" });
  const [h, p, g] = [hours, hourly, gross].map((node) => node.querySelector("input"));
  const fromHour = () => { if (h.value && p.value) g.value = String(Math.round((Number(h.value) * cents(typed(p.value))) / 100)); };
  h.addEventListener("input", fromHour);
  p.addEventListener("input", fromHour);
  // A typed sum is kept, and the pay by the hour follows it in the table.
  g.addEventListener("input", () => { p.value = ""; });
  return [day, hours, hourly, gross, field("Locul desfășurării activității", "place", r.place ?? ""), field("Explicație", "note", r.note)];
}
const registerRead = (v) => ({ date: v.date || null, hours: Number(v.hours || 0), hourly: v.hourly ? typed(v.hourly) : null, gross: lei(v.gross), place: v.place ?? "", note: v.note,
  cas_base: lei(v.cas_base), cass_base: lei(v.cass_base) });
const newEntry = () => ({ date: `${month()}-01`, hours: 8, hourly: null, gross: "0.00", cas_base: "0.00", cass_base: "0.00", place: "", note: "" });

/** The day after the last entry of the register, or the first one of the month with a contract. */
function nextDay(e, rows) {
  const last = rows.map((r) => r.date).sort().at(-1);
  if (last) return iso(new Date(Number(last.slice(0, 4)), Number(last.slice(5, 7)) - 1, Number(last.slice(8)) + 1));
  return [`${month()}-01`, e.hired].sort().at(-1);
}

/** The register of one person, in the lower table of `Salariați`. */
export async function personRegister(slot, e) {
  if (!allowed("incomes")) return slot.replaceChildren(el("p", { class: "note" }, "Nu aveți dreptul de a vedea registrul acestei persoane."));
  const rows = await book("GET", `/income-register${query({ employee: e.id })}`);
  const holder = el("div");
  let selected = null;
  const again = () => personRegister(slot, e);
  const edit = (r) => {
    const node = el("form", { class: "form" }, ...entryFields(e.contract, r));
    node.append(el("div", { class: "bar" }, main("_Salvez", async () => {
      await book(r.id ? "PUT" : "POST", r.id ? `/income-records/${r.id}` : "/income-records", { ...registerRead(values(node)), employee: e.id });
      await again();
      say("Salvat");
    }), cancel(holder)));
    holder.replaceChildren(node);
    node.querySelector("input").focus();
  };
  const chosen = (work) => () => (selected ? work(selected) : say("Selectați o poziție", true));
  slot.replaceChildren(el("div", { class: "bar" }, button("Adaug poziție", () => edit({ ...newEntry(), date: nextDay(e, rows) })), button("Modific poziția", chosen(edit)), button("Șterg poziția", chosen(async (r) => {
    if (!(await ask(`Ștergeți poziția din ${roDate(r.date)}?`))) return;
    await book("DELETE", `/income-records/${r.id}`);
    await again();
  }))), holder, grid(registerColumns(e.contract === "day_labourer", rows), rows, { total: rows, remember: (r) => { selected = r; } }));
}

/** The columns of the reference program, then the kind and the day, which it does not show. */
function incomeColumns(lines) {
  const flat = (l) => (cents(l.gross) ? `${((cents(l.expense) * 100) / cents(l.gross)).toFixed(2)}%` : "");
  const contributions = (l) => (cents(l.cas_base) > cents(l.cass_base) ? l.cas_base : l.cass_base);
  return [text("Cod", "code"), text("Nume", "name"), text("Prenume", "first_name"), num("Timp lucrat", "hours"), sum("Venit brut", "gross", lines),
    { title: "%", num: true, show: flat }, sum("Suma forfetară", "expense", lines), { title: "Baza calcul contribuții", num: true, show: (l) => money(contributions(l)) },
    sum("C.A.S.", "cas", lines), sum("Ctr. fond sănătate", "cass", lines), sum("Venit bază calcul", "base", lines), sum("Impozit", "tax", lines), sum("Venit net", "net", lines),
    { title: "Avans", num: true, show: () => "" }, sum("Rest plată", "net", lines), { title: "Tip", show: (l) => labelOf(otherContracts, l.kind) }, date("Data", "date")];
}

async function incomes(root) {
  const [statements, employees, all] = await Promise.all(["/income-payrolls", "/employee-names", "/income-records"].map((p) => book("GET", p)));
  const people = employees.filter((e) => otherContracts.some(([k]) => k === e.contract));
  const nameOf = (id) => { const e = people.find((p) => p.id === id); return e ? `${e.code} ${e.name}` : ""; };
  let current = statements.find((p) => p.id === app.incomeId) ?? statements.at(-1) ?? null;
  const holder = el("div"), detail = el("div"), below = el("div"), register = el("div");
  const again = () => open("incomes");
  const chosen = (work) => () => (current ? work(current) : say("Selectați un borderou", true));

  const add = () => form(holder, "Borderou nou", [field("Luna", "month", month(), { type: "month", required: true }), field("Data plății", "payment_date", "", { type: "date" })], async (v) => {
    const made = await book("POST", "/income-payrolls", { month: v.month, payment_date: v.payment_date || null });
    app.incomeId = made.id;
    await again();
  });
  const payment = async (p) => {
    const proposal = await book("GET", `/income-payrolls/${p.id}/payment`);
    const when = field("Data plății", "date", proposal.date, { type: "date" });
    const lines = proposal.lines.map((due) => ({ due, treasury: el("input", { "aria-label": `Cont plată ${due.account}`, value: "5121", list: "account-list" }),
      value: el("input", { "aria-label": `Sumă de plată ${due.account}`, inputmode: "decimal", value: short(((cents(due.total) - cents(due.paid)) / 100).toFixed(2)) }) }));
    below.replaceChildren(el("h2", {}, `Plată ${proposal.document}`), el("div", { class: "bar" }, when),
      grid([{ title: "Cont", show: (l) => l.due.account }, { title: "Explicație", show: (l) => l.due.text }, { title: "Datorat", num: true, show: (l) => money(l.due.total) },
        { title: "Achitat", num: true, show: (l) => money(l.due.paid) }, { title: "Cont plată", show: (l) => l.treasury }, { title: "Suma", show: (l) => l.value }], lines),
      el("div", { class: "bar" }, main("_Salvez", async () => {
        const paid = lines.filter((l) => cents(typed(l.value.value))).map((l) => ({ account: l.due.account, treasury: l.treasury.value.trim(), amount: typed(l.value.value) }));
        if (!paid.length) return say("Completați suma de plată", true);
        await book("POST", `/income-payrolls/${p.id}/payment`, { date: values(when).date, lines: paid });
        await payment(p);
        say("Plata a fost înregistrată");
      }), cancel(below)));
  };
  const accounts = () => form(holder, "Conturile notelor", [choice("Tip", "kind", otherContracts, "day_labourer"),
    ...[["expense", "Cheltuială"], ["payable", "Datorat persoanelor"], ["tax", "Impozit"], ["cas", "CAS"], ["cass", "CASS"]].map(([k, l]) => field(l, k, "", { list: "account-list" }))], async (v) => {
    const { kind, ...rest } = v;
    await book("PUT", `/income-accounts/${kind}`, rest);
    say("Conturile au fost salvate");
  });
  const fillAccounts = async () => {
    const node = accounts();
    const load = async () => {
      const got = await book("GET", `/income-accounts/${node.querySelector("[name=kind]").value}`);
      for (const [k, v] of Object.entries(got)) node.querySelector(`[name=${k}]`).value = v;
    };
    node.querySelector("[name=kind]").addEventListener("change", guarded(load));
    await load();
  };

  const showStatement = async () => {
    if (!current) return detail.replaceChildren();
    app.incomeId = current.id;
    const { lines, obligations } = await book("GET", `/income-payrolls/${current.id}`);
    detail.replaceChildren(el("h2", {}, `Borderoul din ${monthTitle(current.month)}`),
      el("div", { class: "printout" }, grid(incomeColumns(lines), lines, { total: lines })),
      ...(obligations.length ? [el("h2", {}, "Obligații pentru declarația 112"), grid([text("Cod", "code"), text("Denumire", "name"), sum("Suma", "amount")], obligations)] : []));
  };

  const act = (path, message) => chosen(async (p) => {
    await book("POST", `/income-payrolls/${p.id}/${path}`, {});
    await again();
    say(message);
  });
  const buttons = [
    button("_Adaug", add),
    button("_Șterg", chosen(async (p) => {
      if (!await ask(`Ștergeți borderoul din ${monthTitle(p.month)}?`)) return;
      await book("DELETE", `/income-payrolls/${p.id}`);
      await again();
    }), { disabled: current?.validated }),
    button("Act_ualizare date", act("refresh", "Datele au fost actualizate"), { disabled: current?.validated }),
    button("_Validez", act("validation", "Borderoul a fost validat"), { disabled: current?.validated }),
    button("_Devalidez", act("devalidation", "Borderoul a fost devalidat"), { disabled: !current?.validated }),
    button("N._C.", chosen(async (p) => below.replaceChildren(el("h2", {}, "Nota contabilă"), entryGrid(withHeaders(await book("GET", `/income-payrolls/${p.id}/entries`))))), { disabled: !current?.validated }),
    button("_Plată", chosen(payment), { disabled: !current?.validated }),
    button("Tipărire", () => print()),
    button("Conturi", fillAccounts),
  ];
  const list = grid([{ title: "Luna", show: (p) => monthTitle(p.month), sort: (p) => p.month }, date("Data plății", "payment_date"), sum("Brut", "gross"), sum("CAS", "cas"), sum("CASS", "cass"),
    sum("Impozit", "tax"), sum("Net", "net"), flag("Validat", "validated")], statements,
  { selected: (p) => p.id === current?.id, onselect: (p) => { app.incomeId = p.id; guarded(again)(); } });

  await showStatement();
  // Only a day labourer has hours.
  register.addEventListener("change", (e) => {
    if (e.target.name === "employee") e.target.form.elements.hours.required = people.find((p) => p.id === Number(e.target.value))?.contract === "day_labourer";
  });
  await records(register, {
    title: "Registrul zilierilor și datele veniturilor", path: "/income-records", from: "/income-register",
    // The bar of the statements above has its own "Adaug" and "Șterg".
    names: ["Adaug linie", "Modific linia", "Șterg linia"],
    columns: [{ title: "Persoana", show: (r) => nameOf(r.employee) }, ...registerColumns(true).slice(0, 5), sum("Baza CAS", "cas_base"), sum("Baza CASS", "cass_base"), text("Locul desfășurării activității", "place"), text("Explicație", "note")],
    blank: () => ({ ...newEntry(), employee: people[0]?.id, hours: 0 }),
    fields: (r) => [choice("Persoana", "employee", people.map((p) => [String(p.id), `${p.name} (${labelOf(otherContracts, p.contract)})`]), String(r.employee)),
      field("Data", "date", r.date, { type: "date", required: true }), field("Ore (zilieri)", "hours", r.hours || "", { inputmode: "numeric", required: people.find((p) => p.id === r.employee)?.contract === "day_labourer" }), field("Brut/oră (zilieri)", "hourly", r.hourly ? short(r.hourly) : "", { inputmode: "decimal", oninput: (e) => { e.target.form.elements.gross.required = !e.target.value; } }), field("Suma brută", "gross", blankable(r.gross), { inputmode: "decimal", required: true }),
      field(baseLabels.cas_base, "cas_base", blankable(r.cas_base), { inputmode: "decimal" }), field(baseLabels.cass_base, "cass_base", blankable(r.cass_base), { inputmode: "decimal" }),
      field("Locul desfășurării activității (zilieri)", "place", r.place ?? ""), field("Explicație", "note", r.note)],
    read: (v) => ({ ...registerRead(v), employee: Number(v.employee) }),
  });
  show(root, "Zilieri, drepturi de autor, arendă, sportivi", payrollTabs("incomes"),
    el("p", { class: "note" }, "1. Adăugați persoana în Salariați, cu tipul de contract potrivit. 2. Treceți zilele și veniturile în registrul de jos. 3. „Adaug” sus face borderoul lunii din registru. 4. „Validez”. După o schimbare în registru: „Actualizare date”."),
    el("p", { class: "note" }, `Registrul are ${counted(all.length, "înregistrare", "înregistrări")}. O persoană fără zile în registru într-o lună intră în borderou cu suma din Salariați.`),
    el("div", { class: "bar" }, ...buttons), holder, el("h2", {}, "Borderouri lunare"), list, below, detail, register);
}

// ---------------------------------------------------------------- Declarations

const declarationTabs = [["d205", "Declarația 205"], ["d101", "Declarația 101"], ["d710", "Declarația 710"], ["orders", "Ordine de plată"]];

/** Declaration 205 as in the reference program: every kind of income, and the persons of the chosen one. */
async function d205(content, root) {
  root.layout = "d205";
  // As the reference program, last year is proposed: the return of a year is filed in the next one.
  const year = app.d205Year ?? Math.max(2025, Number(newDate().slice(0, 4)) - 1);
  const answer = await book("GET", `/d205${query({ year })}`);
  const { rows } = answer;
  // The official list writes a letter with its index as "k^1".
  const kinds = answer.kinds.map(([code, name]) => [code, name.replace("(2) k^1))", "alin. (2) lit. k¹))")]);
  let kind = app.d205Kind ??= kinds[0][0];
  const holder = el("div");
  let selected = null;
  const again = () => open("declarations");
  const picker = field("An", "year", year, { type: "number", min: 2025, max: 2100 });
  picker.addEventListener("change", guarded(async (e) => { app.d205Year = Number(e.target.value) || year; await again(); }));
  const rectifying = Boolean(app.d205Rectifying);
  const tick = check("Declarație rectificativă", "d_rec", rectifying);
  tick.title = "Cuprinde numai pozițiile corectate; debifați celelalte. O poziție se șterge de la ANAF trimițând-o cu sumele zero.";
  tick.addEventListener("change", guarded(async (e) => { app.d205Rectifying = e.target.checked; await again(); if (app.d205Rectifying) say(tick.title); }));
  /** The two amounts that only some kinds have, under the titles that the reference program gives them. */
  const pairOf = (of) => (of === "08" ? [["distributed", "Dividende distribuite"], ["paid", "Dividende plătite"]] : of === "25" ? [["gain", "Câștig"], ["loss", "Pierdere"]] : []);
  const edit = (r) => {
    const amounts = [...pairOf(r.kind), ...(r.kind === "25" ? [] : [["base", "Bază de calcul"], ["tax", "Impozit reținut"]]),
      ...(r.kind === "29" ? [["in_kind", "Venit brut în natură"], ["guarantee", "Garanție folosită ca chirie"]] : [])];
    const node = el("form", { class: "form" }, field("Nume și prenume", "name", r.name, { required: true }), field("CNP sau NIF", "cnp", r.cnp, { required: true }),
      ...amounts.map(([k, l]) => field(l, k, blankable(r[k]), { inputmode: "decimal" })),
      ...(["26", "27"].includes(r.kind) ? [choice("Regim fiscal", "regime", [["2", "Impozit final"], ["3", "Neimpozabil prin convenție"]], String(r.regime))] : []),
      // Dividends, interest, liquidations and prizes of non-residents go on declaration 207.
      ...(["08", "09", "11", "12"].includes(r.kind) ? [] : [check("Nerezident", "nonresident", r.nonresident), field("Statul de rezidență (2 litere)", "state", r.state, { required: r.nonresident }), field("Cod fiscal din străinătate", "foreign_code", r.foreign_code)]));
    node.append(el("div", { class: "bar" }, main("_Salvez", async () => {
      const v = values(node);
      const body = { ...r, ...v, year, regime: Number(v.regime ?? r.regime), ...Object.fromEntries(amounts.map(([k]) => [k, lei(v[k])])) };
      if (r.kind !== "25" && !cents(body.base) && !await ask("Baza de calcul necompletată. Continuați?")) return;
      await book(r.id ? "PUT" : "POST", r.id ? `/d205/${r.id}` : "/d205", body);
      await again();
    }), cancel(holder)));
    const abroad = node.querySelector("[name=nonresident]");
    if (abroad) {
      const greyed = () => {
        for (const name of ["state", "foreign_code"]) node.querySelector(`[name=${name}]`).disabled = !abroad.checked;
        node.querySelector("[name=state]").required = abroad.checked;
      };
      abroad.addEventListener("change", greyed);
      greyed();
    }
    holder.replaceChildren(node);
    node.querySelector("[name=name]").focus();
  };
  const chosen = (work) => () => (selected?.kind === kind ? work(selected) : say("Selectați o poziție", true));
  /** The positions that a rectifying return leaves out. */
  const left = new Set();
  const wanted = () => ({ year, rectifying, rows: rectifying ? rows.filter((r) => !left.has(r.id)).map((r) => r.id) : null });
  const included = { title: "În fișier", show: (r) => el("input", { type: "checkbox", "aria-label": `În rectificativă: ${r.name}`, checked: !left.has(r.id),
    onchange: (e) => (e.target.checked ? left.delete(r.id) : left.add(r.id)) }) };
  const pair = [0, 1].map((at) => ({ ...amount("", (r) => r[pairOf(r.kind)[at]?.[0]] ?? "0"), class: "by-kind" }));
  const persons = grid([...(rectifying ? [included] : []), { ...text("Nume și prenume", "name"), tip: (r) => (r.auto ? "Preluat din contabilitate" : "Completat de dvs.") }, text("CNP sau NIF", "cnp"), ...pair,
    { ...amount("Bază de calcul", (r) => r.base), key: "base" }, { ...amount("Impozit reținut", (r) => r.tax), key: "tax" },
    { title: "Impozit final", box: true, show: (r) => (r.regime === 2 ? el("span", { class: "tick" }, "da") : "") }], rows, { remember: (r) => { selected = r; } });
  // A filter of the user works inside the chosen kind.
  const { filter } = persons.model;
  persons.model.filter = (wanted) => filter((r) => r.kind === kind && (!wanted || wanted(r)));
  const heading = el("h2");
  // The two columns show only for the kinds that have them, each under its own name.
  const follow = () => {
    const own = pairOf(kind);
    persons.classList.toggle("no-pair", !own.length);
    persons.querySelectorAll("thead th.by-kind").forEach((title, at) => {
      pair[at].key = own[at]?.[0];
      pair[at].title = own[at]?.[1] ?? "";
      title.firstChild.textContent = pair[at].title;
    });
    heading.textContent = `Beneficiari: ${kinds.find(([code]) => code === kind).join(". ")}`;
    persons.model.filter(null);
  };
  follow();
  const perKind = kinds.map(([code, name]) => {
    const mine = rows.filter((r) => r.kind === code);
    const total = (key) => (mine.reduce((s, r) => s + cents(r[key]), 0) / 100).toFixed(2);
    return { kind: code, name: `${code}. ${name}`, persons: mine.length, base: total("base"), tax: total("tax") };
  });
  const totals = [text("Natura veniturilor", "name"), num("Nr. persoane", "persons"), amount("Total bază de calcul impozit", (r) => r.base), amount("Total impozit reținut", (r) => r.tax)];
  const natures = grid(totals, perKind, { aside: true, selected: (r) => r.kind === kind, onselect: (r) => { kind = app.d205Kind = r.kind; holder.replaceChildren(); follow(); } });
  natures.classList.add("natures");
  natures.setAttribute("aria-label", "Natura veniturilor");
  const printed = () => printSheet(el("article", {}, el("h2", {}, `Declarația 205, anul ${year}`), el("p", {}, app.firm.name),
    ...perKind.filter((k) => k.persons).flatMap((k) => [el("h3", {}, k.name), sheet(["Nume + Prenume", "CNP", ...pairOf(k.kind).map(([, l]) => l), "Bază de calcul", "Impozit reținut"],
      [...rows.filter((r) => r.kind === k.kind).map((r) => [r.name, r.cnp, ...pairOf(k.kind).map(([key]) => money(r[key])), money(r.base), money(r.tax)]),
        ["Total", "", ...pairOf(k.kind).map(() => ""), money(k.base), money(k.tax)]])])));
  content.append(el("div", { class: "bar stay" }, picker, tick,
    button("Actualizare date", async () => { await book("POST", "/d205/refresh", { year }); await again(); say("Datele au fost preluate"); })),
  el("p", { class: "note" }, "Salariile, drepturile de autor, arenda și contractele sportive se declară în D112, nu aici (art. 132 alin. (2))."),
  ...(rectifying ? [el("p", { class: "note" }, tick.title)] : []),
  natures,
  el("div", { class: "bar" },
    button("_Adaug", () => edit({ kind, name: "", cnp: "", nonresident: false, state: "", foreign_code: "", regime: kind === "25" ? 0 : 2 })),
    button("_Modific", chosen(edit)),
    button("Ște_rg", chosen(async (r) => {
      if (!await ask(`Ștergeți ${r.name}?`)) return;
      await book("DELETE", `/d205/${r.id}`);
      await again();
    })),
    ...declarationButtons(() => made("/d205/xml", wanted()), { form: () => ["/d205/form", wanted()] }),
    button("Tipărire", printed)),
  heading, holder, persons);
}

async function orders(content) {
  const treasury = await book("GET", "/treasury-accounts");
  const slot = el("div");
  const accounts = el("form", { class: "form" }, field("Trezoreria", "name", treasury.name), field("IBAN contul unic (5503)", "single_account", treasury.single_account),
    field("IBAN CAM", "cam_account", treasury.cam_account), field("IBAN TVA", "vat_account", treasury.vat_account));
  accounts.append(el("div", { class: "bar" }, button("Salvez conturile", async () => { await book("PUT", "/treasury-accounts", values(accounts)); say("Conturile au fost salvate"); })));
  const choose = el("form", { class: "form" }, choice("Declarația", "source", [["112", "112 (salarii și alte venituri)"], ["100", "100 (trimestrul)"], ["300", "300 (TVA de plată)"], ["301", "301 (decont special)"], ["101", "101 (anul, luna decembrie)"]], app.orderSource ?? "112"),
    field("Luna", "month", app.orderMonth ?? month(), { type: "month" }), field("Data ordinului", "date", newDate(), { type: "date" }));
  choose.append(el("div", { class: "bar" },
    main("Ordine de plată", async () => {
      const made = await book("GET", `/payment-orders${query(values(choose))}`);
      slot.replaceChildren(orderSheets(made), el("div", { class: "bar" }, button("Tipărire", () => print())));
    }),
    button("Tipărire OP-FV...", () => { const v = values(choose); return taxOrderWindow(v.source, v.month); })));
  const file = el("form", { class: "form" }, formatChoice(), field("Primul număr de ordin", "number", "", { inputmode: "numeric" }), check("Urgent", "urgent"));
  file.append(el("div", { class: "bar" }, button("Fișier pentru bancă", () => download("/payment-orders/xml", { ...values(choose), ...values(file) }))));
  content.append(el("h2", {}, "Conturile trezoreriei"), accounts, el("h2", {}, "Ordine de plată"), choose, file, slot);
}

async function declarations(root) {
  const tab = app.declarationTab ?? "d205";
  const content = el("div");
  const tabs = el("div", { class: "bar" }, ...declarationTabs.map(([key, label]) => button(label, async () => {
    app.declarationTab = key;
    await open("declarations");
  }, { "aria-pressed": String(key === tab) })));
  try {
    await { d205: (node) => d205(node, root), d101: declaration101, d710: (node) => declaration710(node, month()), orders }[tab](content);
  } catch (error) {
    content.replaceChildren(el("p", { class: "note" }, error.message));
  }
  // The parts of declaration 205 take their places in the window, as in the reference program.
  show(root, "Declarații anuale și ordine de plată", tabs, ...(tab === "d205" ? content.childNodes : [content]));
}

// ---------------------------------------------------------------- Documents

/** A certificate or decision of an employee: the text can be changed before printing. */
export async function documentWindow(slot, employee, first = "employment") {
  const templates = await book("GET", "/templates");
  const pick = choice("Document", "key", templates.map((t) => [t.key, t.title]), first);
  const on = field("Data", "date", iso(today), { type: "date" });
  const from = field("Venituri din luna", "from", "", { type: "month" });
  const to = field("până în luna", "to", "", { type: "month" });
  const purpose = field("Servește la", "purpose", "", { maxlength: 200 });
  const body = el("textarea", { rows: 22, cols: 100, "aria-label": "Textul documentului", class: "wide" });
  const printed = el("pre", { class: "printout document" });
  body.addEventListener("input", () => { printed.textContent = body.value; });
  const load = async () => {
    const template = templates.find((t) => t.key === values(pick).key).body;
    from.hidden = to.hidden = !/\{\{(venituri|cm_fnuass)\}\}/.test(template);
    purpose.hidden = !template.includes("{{serveste}}");
    const chosen = Object.entries({ from: values(from).from, to: values(to).to, purpose: values(purpose).purpose }).filter(([, v]) => v);
    const made = await book("GET", `/employees/${employee.id}/document${query({ key: values(pick).key, date: values(on).date, ...Object.fromEntries(chosen) })}`);
    body.value = printed.textContent = made.body;
  };
  for (const node of [pick, on, from, to, purpose]) node.addEventListener("change", guarded(load));
  const model = () => {
    const template = templates.find((t) => t.key === values(pick).key);
    const text = el("textarea", { rows: 22, cols: 100, name: "body" });
    text.value = template.body;
    form(slot, `Modelul „${template.title}” (câmpurile {{...}} se completează automat)`, [el("label", { class: "wide" }, "Text", text)], async (v) => {
      await book("PUT", `/templates/${template.key}`, v);
      await documentWindow(slot, employee, template.key);
      say("Modelul a fost salvat");
    });
  };
  slot.replaceChildren(el("h2", {}, `Documente: ${employee.name} ${employee.first_name}`),
    el("div", { class: "bar" }, pick, on, from, to, purpose, main("_Tipărire", () => print()), button("Modific modelul", model), cancel(slot)), body, printed);
  await load();
}

// ---------------------------------------------------------------- Employee file

/** Reads a chosen CSV or TXT file and sends it. */
export function importWindow(slot, path, columns, done) {
  // Fixed assets also come from an old workbook, which the server reads.
  const old = path === "/assets/import";
  const people = path === "/employees/import";
  const accept = old ? ".csv,.txt,.xml,.xlsx,.xls" : people ? ".csv,.txt,.xml,.xlsx,.rvs" : ".csv,.txt,.xml,.xlsx";
  const input = el("input", { type: "file", accept, "aria-label": "Fișierul de importat" });
  const revisal = people ? " Se poate alege și registrul exportat din Revisal în format XML." : "";
  slot.replaceChildren(el("h2", {}, "Import din fișier"), el("p", { class: "note" }, `Primul rând numește coloanele: ${columns}.${revisal}`),
    el("div", { class: "bar" }, fileField(input), main("Importă fișierul", async () => {
      const file = input.files[0];
      if (!file) return say("Alegeți fișierul", true);
      const name = file.name.toLowerCase();
      if (name.endsWith(".rvs")) return say("Fișierul .rvs nu poate fi citit. Exportați registrul din Revisal în format XML și alegeți acel fișier.", true);
      if (file.size > (people && name.endsWith(".xml") ? 5 * 1024 * 1024 : 1_000_000)) return say("Fișierul este prea mare", true);
      const result = old && name.endsWith(".xls")
        ? await api("POST", `/api/companies/${app.firm.code}${path}-xls`, file)
        : await book("POST", path, { content: name.endsWith(".xlsx") ? await xlsxText(file) : await file.text() });
      const counts = `Adăugate: ${result.added}, existente: ${result.skipped}`;
      // Notes stay on the screen until they are read; the list is drawn again after.
      if (result.notes) slot.replaceChildren(el("h2", {}, "Rezultatul importului"), el("p", {}, counts), ...result.notes.map((note) => el("p", { class: "note" }, note)), el("div", { class: "bar" }, button("Închide", done)));
      else await done();
      say(counts);
    }), cancel(slot)));
}

async function bankAndSeniority(slot, e) {
  const detail = await book("GET", `/employees/${e.id}/detail`);
  form(slot, `Cont bancar și vechime: ${e.name} ${e.first_name}`, [field("Cont IBAN (plata pe card)", "iban", detail.iban),
    ...[["previous_years", "Vechime anterioară: ani"], ["previous_months", "luni"], ["previous_days", "zile"]].map(([k, l]) => field(l, k, detail[k], { inputmode: "numeric" }))], async (v) => {
    await book("PUT", `/employees/${e.id}/detail`, { iban: v.iban, previous_years: Number(v.previous_years || 0), previous_months: Number(v.previous_months || 0), previous_days: Number(v.previous_days || 0) });
    slot.replaceChildren();
    say("Salvat");
  });
}

async function salaryHistory(slot, e) {
  const rows = await book("GET", `/employees/${e.id}/history`);
  let selected = null;
  slot.replaceChildren(el("h2", {}, `Istoric salariu: ${e.name} ${e.first_name}`),
    el("div", { class: "bar" }, button("Șterg linia", async () => {
      if (!selected) return say("Selectați o linie", true);
      await book("DELETE", `/salary-history/${selected.id}`);
      await salaryHistory(slot, e);
    }), cancel(slot)),
    grid([date("De la", "since"), sum("Salariu brut", "salary"), sum("Salariu orar", "hourly"), num("Ore pe zi", "daily_hours"), text("Funcție", "job"), text("Cod COR", "cor_code"), text("Act", "document")],
      rows, { remember: (r) => { selected = r; } }));
}

/**
 * `Modificare salarii pentru salariații permanenți`: the program proposes the new salaries,
 * each one can be typed over, and only the ticked ones are changed.
 */
async function raise(slot, again) {
  const since = field("De la data", "since", `${month()}-01`, { type: "date" });
  const how = choice("Majorare prin", "by", [["percent", "Procent"], ["amount", "Sumă adăugată"], ["value", "Salariu nou"]], "percent");
  const value = field("Majorează cu", "value", "", { inputmode: "decimal" });
  const act = field("Act adițional", "document");
  const table = el("div");
  let lines = [];
  const propose = async (by, amount) => {
    const rows = await book("GET", `/salary-raise${query({ since: values(since).since, by, value: amount })}`);
    lines = rows.map((r) => {
      const tick = el("input", { type: "checkbox", "aria-label": `Preluat ${r.code}`, checked: r.new_salary !== r.salary });
      const input = el("input", { "aria-label": `Salariul nou ${r.code}`, value: short(r.new_salary), inputmode: "decimal", size: 10, oninput: () => { tick.checked = true; } });
      return { ...r, tick, input };
    });
    table.replaceChildren(lines.length
      ? grid([text("Cod", "code"), text("Nume", "name"), text("Prenume", "first_name"), date("Data angajării", "hired"), text("CNP", "cnp"), num("Norma", "norm"),
        sum("Salariu anterior", "salary"), { title: "Salariul nou", num: true, show: (l) => l.input }, { title: "Preluat", show: (l) => l.tick }], lines)
      : el("p", { class: "note" }, "Nu există salariați permanenți cu salariu lunar la data aleasă."));
  };
  const execute = main("_Execută", async () => {
    const chosen = lines.filter((l) => l.tick.checked).map((l) => ({ employee: l.employee, salary: typed(l.input.value) }));
    const count = await book("POST", "/salary-raise", { lines: chosen, since: values(since).since, document: values(act).document });
    await again();
    say(`Salarii majorate: ${count}. Transmiteți modificarea în REGES și tipăriți actele adiționale.`);
  });
  since.addEventListener("change", guarded(() => propose("value", "0")));
  slot.replaceChildren(el("h2", {}, "Modificare salarii pentru salariații permanenți"),
    el("div", { class: "bar" }, since, button("Majorează conform salariului minim", () => propose("minimum", "0"))),
    el("div", { class: "bar" }, how, value, button("Aplică", () => propose(values(how).by, lei(values(value).value)))),
    table, el("div", { class: "bar" }, act, execute, cancel(slot)));
  await propose("value", "0");
}

async function awards(slot, e) {
  const kinds = await book("GET", "/award-kinds");
  const list = el("div"), types = el("div");
  slot.replaceChildren(list, types);
  await records(list, {
    title: `Prime și alte drepturi: ${e.name} ${e.first_name}`, path: "/awards", filter: (a) => a.employee === e.id,
    columns: [{ title: "Luna", show: (a) => monthTitle(a.month), sort: (a) => a.month }, { title: "Tip", show: (a) => kinds.find((k) => k.id === a.kind)?.name ?? "" }, sum("Suma brută", "amount")],
    blank: () => ({ month: month(), kind: kinds.find((k) => !k.blocked)?.id, amount: "0.00" }),
    fields: (a) => [field("Luna", "month", a.month, { type: "month", required: true }), choice("Tip", "kind", kinds.filter((k) => !k.blocked || k.id === a.kind).map((k) => [String(k.id), k.name]), String(a.kind)), field("Suma brută", "amount", blankable(a.amount), { inputmode: "decimal", required: true })],
    read: (v) => ({ employee: e.id, month: v.month, kind: Number(v.kind), amount: lei(v.amount) }),
  });
  const due = [["cas", "CAS"], ["cass", "CASS"], ["tax", "Impozit"], ["cam", "CAM"]];
  await records(types, {
    title: "Tipuri de drepturi", path: "/award-kinds",
    columns: [text("Denumire", "name"), { title: "Procent", num: true, show: (r) => blankable(r.percent) }, ...due.map(([k, l]) => ({ title: l, show: (r) => (r[k] ? "da" : "nu") })), flag("Blocat", "blocked")],
    blank: () => ({ name: "", percent: "0.00", cas: true, cass: true, tax: true, cam: true, blocked: false }),
    fields: (r) => [field("Denumire", "name", r.name, { required: true }), field("Procent propus", "percent", blankable(r.percent), { inputmode: "decimal" }), ...due.map(([k, l]) => check(`Se datorează ${l}`, k, r[k])), check("Blocat", "blocked", r.blocked)],
    read: (v) => ({ ...v, percent: lei(v.percent) }),
  });
  list.querySelector("h2").scrollIntoView();
}

async function seniority(slot) {
  const rows = await book("GET", `/seniority${query({ date: iso(today) })}`);
  const span = (s) => `${s.years} a ${s.months} l ${s.days} z`;
  slot.replaceChildren(el("h2", {}, `Vechime la ${roDate(iso(today))}`), el("div", { class: "bar" }, button("Tipărire", () => print()), cancel(slot)),
    el("div", { class: "printout" }, grid([text("Cod", "code"), text("Salariat", "name"), { title: "Anterioară", show: (r) => span(r.previous) }, { title: "La societate", show: (r) => span(r.here) },
      { title: "Totală", show: (r) => span(r.total) }, num("Zile suspendare/CFP (neexcluse)", "suspended_days")], rows)));
}

const workPoints = (slot) => records(slot, {
  title: "Puncte de lucru", path: "/work-points",
  columns: [text("Denumire", "name"), text("Cod fiscal filială", "tax_code"), text("Județ", "county"), text("Localitate", "city"), text("Adresa", "address"), num("SIRUTA", "siruta")],
  blank: () => ({ name: "", tax_code: "", county: "", city: "", address: "", siruta: null }),
  fields: (r) => [field("Denumire", "name", r.name, { required: true }), field("Cod fiscal filială (dacă are)", "tax_code", r.tax_code), field("Județ", "county", r.county),
    field("Localitate", "city", r.city), field("Adresa", "address", r.address), field("Cod SIRUTA", "siruta", r.siruta ?? "", { inputmode: "numeric" })],
  read: (v) => ({ ...v, siruta: v.siruta ? Number(v.siruta) : null }),
});

/** Search in the classification of occupations; a chosen line fills the form. */
export function occupationSearch(pick) {
  const slot = el("div");
  const input = field("Căutare în COR (cod sau denumire)", "cor_search", "", { type: "search" });
  input.addEventListener("input", guarded(async (event) => {
    const found = event.target.value.trim().length < 3 ? [] : await book("GET", `/occupations${query({ q: event.target.value })}`);
    slot.replaceChildren(found.length ? grid([text("Cod", "code"), text("Ocupația", "name")], found, { onselect: pick }) : "");
  }));
  return el("div", { class: "wide" }, input, slot);
}

/** The buttons that the employee screen adds for the employee file. */
export function employeeFileButtons({ chosen, below, reload }) {
  return [
    button("REGES", () => open("reges")),
    button("Adeverințe", chosen((e) => documentWindow(below, e))),
    button("Cont și vechime", chosen((e) => bankAndSeniority(below, e))),
    button("Istoric salariu", chosen((e) => salaryHistory(below, e))),
    button("Prime", chosen((e) => awards(below, e))),
    button("Vechime", () => seniority(below)),
    button("Operare rapidă", () => raise(below, reload)),
    button("Puncte de lucru", () => workPoints(below)),
    button("Import", () => importWindow(below, "/employees/import", "nume; prenume; data_angajarii; nr_contract; data_contract; salariu; norma; cnp; functie; cod_cor; judet; localitate; adresa", reload)),
  ];
}

// ---------------------------------------------------------------- Payment files

/** The files that the banks import, by the names of the server; `true` only for salaries. */
const paymentFormats = [["xml", "ISO 20022 pain.001"], ["arb", "pain.001 în lei, ghidul ARB"], ["bt", "Banca Transilvania, BT Ultra (.CV1)"],
  ["bcr", "BCR George, salarii (.csv)", true], ["brd", "BRD (.csv)"], ["ing", "ING, plăți în lei IBP CEE (.txt)"],
  ["ingcnp", "ING, salarii cu validare CNP (.txt)", true], ["unicredit", "UniCredit MultiCash ROI"], ["csv", "CSV"]];

export const formatChoice = (salary = false) => choice("Format", "format", paymentFormats.filter(([, , only]) => salary || !only), "xml");

// ---------------------------------------------------------------- Card files

export async function cardWindow(slot, payroll) {
  const options = el("form", { class: "form" }, choice("Se plătește", "what", [["rest", "Rest de plată"], ["advance", "Avans"]], "rest"),
    formatChoice(true), field("Data plății", "date", payroll.payment_date, { type: "date" }),
    choice("Banca salariatului", "bank", [["", "toate"], ...banks], ""),
    field("Primul număr de ordin", "number", "", { inputmode: "numeric" }), check("Urgent", "urgent"),
    field("Convenția de salarii cu BCR", "convention", "", { maxlength: 20 }));
  options.append(el("div", { class: "bar" }, main("Generează fișierul", () => download(`/payrolls/${payroll.id}/card`, values(options))), cancel(slot)));
  slot.replaceChildren(el("h2", {}, `Fișier pentru card, stat nr. ${payroll.number}`),
    el("p", { class: "note" }, "Intră salariații cu IBAN completat (Salariați, Cont și vechime). Contul societății este cel din Configurare societăți; formatul unei bănci ia contul de la acea bancă."), options);
}

// ---------------------------------------------------------------- REGES

const statusNames = { pending: "de transmis", sent: "transmis, fără răspuns", confirmed: "confirmat", error: "eroare" };
const registerFields = [["study_level", "Nivel studii"], ["contract_type", "Contract tip"], ["duration", "Tip durată"], ["end_date", "Contract data sfârșit", "date"], ["end_exception", "Excepție dată sfârșit"],
  ["norm", "Norma"], ["work_time", "Repartizare timp muncă"], ["interval", "Interval timp muncă"], ["distribution", "Repartizare muncă"], ["shift", "Tip tură"], ["distribution_note", "Detalii repartizare"],
  ["start_hour", "Ora început program", "time"], ["end_hour", "Ora sfârșit program", "time"], ["workplace", "Tip loc muncă"], ["county", "Județ loc muncă"], ["siruta", "SIRUTA loc muncă", "number"],
  ["details", "Detalii contract"], ["old_number", "Contract număr vechi"], ["old_date", "Contract data vechi", "date"], ["id_document", "Tip act de identitate"], ["nationality", "Naționalitate"],
  ["home_country", "Țara domiciliu"], ["home_siruta", "SIRUTA domiciliu", "number"], ["old_cnp", "CNP vechi"], ["mentions", "Mențiuni"], ["handicap_kind", "Tip handicap"], ["handicap_degree", "Grad handicap"],
  ["invalidity", "Grad invaliditate"], ["handicap_date", "Data certificat", "date"], ["handicap_number", "Nr. certificat handicap"], ["handicap_until", "Data valabilitate", "date"], ["permit_kind", "Tip autorizație"],
  ["permit_exception", "Excepție autorizație (articol)"], ["permit_number", "Număr autorizație"], ["permit_from", "Început autorizație", "date"], ["permit_to", "Sfârșit autorizație", "date"]];

/** A legal ground as it is written in a decision: `Art52Alin1LiteraC1` is `art. 52 alin. (1) lit. c1)`. */
export const article = (code) => (code ?? "").replace(/^Art(\d+)(?:Alin(\d+))?(?:Lit(?:era)?([A-Z]\d?))?$/,
  (_, number, paragraph, letter) => `art. ${number}${paragraph ? ` alin. (${paragraph})` : ""}${letter ? ` lit. ${letter.toLowerCase()})` : ""}`);

async function reges(root) {
  // Leave typed in `Concedii` becomes suspensions of the history when the screen opens.
  await book("POST", "/reges/suspensions", {}).catch(() => {});
  const [register, employees, lists] = await Promise.all([book("GET", "/reges"), book("GET", "/employees"), book("GET", "/reges/lists")]);
  const people = employees.filter((e) => e.contract === "permanent");
  const { operations, kinds, choices } = register;
  const mine = (e) => operations.filter((o) => o.employee === e.id);
  const colour = (e) => (mine(e).some((o) => o.status === "error") ? "reges-error" : mine(e).some((o) => o.status === "pending") ? "reges-pending" : mine(e).some((o) => o.status === "sent") ? "reges-sent" : "");
  let current = people.find((e) => e.id === app.regesEmployee) ?? people[0] ?? null;
  const below = el("div"), history = el("div");
  const ticked = new Set();
  const again = () => open("reges");
  const chosen = (work) => () => (current ? work(current) : say("Selectați un salariat", true));
  let line = null;

  const fields = chosen(async (e) => {
    const [record, countries] = await Promise.all([book("GET", `/reges/records/${e.id}`), book("GET", "/nationalities")]);
    const named = { end_exception: lists.end_exception };
    const input = ([key, label, type]) => {
      if (choices[key]) {
        const names = new Map(named[key] ?? []);
        return choice(label, key, choices[key].map((v) => [v, v ? names.get(v) ?? v : "(implicit)"]).concat(choices[key].includes("") ? [] : [["", "(implicit)"]]), record[key] ?? "");
      }
      return field(label, key, record[key] ?? "", type ? { type } : ["nationality", "home_country"].includes(key) ? { list: "country-list", placeholder: "România" } : {});
    };
    const node = form(below, `Date de registru: ${e.name} ${e.first_name}`, [field("ID salariat din REGES", "employee_ref", record.employee_ref), field("ID contract din REGES", "contract_ref", record.contract_ref),
      ...registerFields.map(input), el("datalist", { id: "country-list" }, ...countries.map((c) => el("option", { value: c })))], async (v) => {
      for (const [key, , type] of registerFields) if (type === "date") v[key] = v[key] || null; else if (type === "number") v[key] = v[key] ? Number(v[key]) : null;
      await book("PUT", `/reges/records/${e.id}`, v);
      below.replaceChildren();
      say("Salvat");
    });
    const get = (name) => node.querySelector(`[name=${name}]`);
    const shown = () => {
      const foreign = Boolean(get("nationality").value) && get("nationality").value.toLocaleUpperCase("ro") !== "ROMÂNIA";
      for (const name of ["permit_kind", "permit_exception", "permit_number", "permit_from", "permit_to"]) get(name).closest("label").hidden = !foreign;
      get("permit_exception").closest("label").hidden = !foreign || get("permit_kind").value !== "Exceptie";
      get("shift").closest("label").hidden = get("distribution").value !== "Schimburi";
    };
    node.addEventListener("change", shown);
    shown();
  });
  /** `Stare curentă` chooses the operation and the articles that may justify it. */
  const states = [["", "(alegeți operația)", "", null], ["Activ", "Activ", "ModificareContract", null], ["Suspendat", "Suspendat", "SuspendareContract", "suspension"],
    ["Detasat", "Detașat", "PropunereDetasareContract", null], ["Incetat", "Încetat", "IncetareContract", "termination"], ["Reactivat", "Reactivat", "ReactivareContract", "reactivation"],
    ["Mutat", "Mutat", "PropunereMutareContract", null]];
  const groundsOf = (list) => [["", ""], ...(list ? lists[list] ?? [] : [...lists.suspension ?? [], ...lists.termination ?? []])
    .map(([code, name]) => [code, `${code} - ${name}`.slice(0, 110)])];
  const add = chosen(async (e) => {
    const countries = await book("GET", "/nationalities");
    const node = form(below, `Operație nouă: ${e.name} ${e.first_name}`, [choice("Stare curentă", "state", states.map(([k, l]) => [k, l]), ""), choice("Tip operație", "operation", kinds, "InregistrareSalariat"),
      field("Data consemnării", "recorded", iso(today), { type: "date", required: true }), field("Data efectului (început, încetare, reactivare)", "effective", "", { type: "date" }),
      field("Data sfârșit / încetare suspendare", "end", "", { type: "date" }),
      choice("Temei legal", "ground", groundsOf(null), ""),
      field("Explicație / motiv", "explanation"), choice("Tip document", "document_kind", [["", ""], ...["ActAditional", "Decizie", "Ordin", "Nota", "HotarareJudecatoreasca"].map((v) => [v, v])], ""),
      field("Număr document", "document_number"), field("Data document", "document_date", "", { type: "date" }),
      field("CUI firmă de detașare sau nou angajator", "target_code"), field("Denumire firmă de detașare sau nou angajator", "target_name"),
      field("Țara firmei de detașare", "target_country", "", { list: "country-list", placeholder: "România" }), el("datalist", { id: "country-list" }, ...countries.map((c) => el("option", { value: c })))], async (v) => {
      delete v.state;
      await book("POST", "/reges", { ...v, employee: e.id, effective: v.effective || null, end: v.end || null, document_date: v.document_date || null });
      await again();
      say("Operația a fost adăugată în istoric");
    });
    node.querySelector("[name=state]").addEventListener("change", (event) => {
      const [, , operation, list] = states.find(([k]) => k === event.target.value);
      if (!operation) return;
      node.querySelector("[name=operation]").value = operation;
      node.querySelector("[name=ground]").replaceChildren(...groundsOf(list).map(([value, label]) => el("option", { value }, label)));
    });
    node.querySelector("[name=operation]").focus();
  });

  const messageGrid = (rows) => grid([{ title: "Primit la", show: (m) => m.received.replace("T", " ").replace("Z", "") }, text("Salariat", "name"),
    { title: "Tip operație", show: (m) => (m.kind ? labelOf(kinds, m.kind) : "") }, text("Recipisă", "receipt"), { title: "Rezultat", show: (m) => (m.success ? "succes" : "eroare") },
    text("Mesaj", "description"), text("Referință", "reference")], rows);
  /** `Mesaje REGES ONLINE`: all, those of the employee, or that of the selected line. */
  const showMessages = async (only) => {
    const all = await book("GET", "/reges/log");
    const rows = only ? all.filter((m) => (line ? m.operation === line.id : m.employee === current?.id)) : all;
    below.replaceChildren(el("h2", {}, "Mesaje REGES ONLINE"), el("div", { class: "bar" },
      button("Redescarc toate mesajele", async () => { await book("POST", "/reges/messages/all", {}); await showMessages(only); }), cancel(below)),
      rows.length ? messageGrid(rows) : el("p", { class: "note" }, "Nu există mesaje."));
  };

  /** `Date de conectare REGES Online`, with the files exported from the portal. */
  const connection = async () => {
    const [setup, kept] = await Promise.all([book("GET", "/reges/connection"), book("GET", "/screen-settings?key=reges_import")]);
    const generated = JSON.parse(kept.value || "{}").generated;
    const node = form(below, "Date de conectare REGES Online", [field("ID angajator", "employer_id", setup.employer_id), field("Utilizator API", "user", setup.user),
      field("Parola API", "password", "", { type: "password", autocomplete: "new-password", placeholder: setup.has_password ? "păstrată" : "" }),
      field("Secretul clientului API (din documentația REGES)", "client_secret", "", { type: "password", autocomplete: "new-password", placeholder: setup.has_secret ? "păstrat" : "" }),
      field("Data (de la care se transmit înregistrările)", "since", setup.since ?? "", { type: "date" }),
      check("Trimiterea este pornită (numai administratorul)", "enabled", setup.enabled)], async (v) => {
      await book("PUT", "/reges/connection", { ...v, since: v.since || null });
      await connection();
      say("Datele de conectare au fost salvate");
    });
    const picker = (label) => el("label", {}, label, fileField(el("input", { type: "file", accept: ".xml", "aria-label": label })));
    const pickers = [picker("Fișier XML salariați"), picker("Fișier XML contracte"), picker("Fișier XML contracte încetate")];
    node.append(el("div", { class: "bar" }, button("Șterg datele de conectare", async () => {
      if (!await ask("Ștergeți datele de conectare REGES ale societății, cu parola și secretul?")) return;
      await book("DELETE", "/reges/connection");
      await connection();
      say("Datele de conectare au fost șterse");
    })));
    node.after(el("p", { class: "note" }, "Parola nu se afișează și nu se verifică la salvare. După ce trimiteți din program, transmiterea din portalul REGES nu mai este posibilă; reveniți din portal dezactivând accesul prin sistem extern (Registru curent)."),
      el("h2", {}, "Import din fișierele exportate de REGES"), el("p", { class: "note" }, "Contractele se potrivesc după număr, iar persoanele după CNP. Fișierul contractelor încetate este necesar numai dacă există."),
      ...(generated ? [el("p", { class: "note" }, `Ultimul import: fișier generat la ${roDate(generated)}.`)] : []),
      el("div", { class: "bar" }, ...pickers, button("Actualizare", async () => {
        const chosenFiles = pickers.map((p) => p.querySelector("input").files[0]).filter(Boolean);
        if (!chosenFiles.length) return say("Alegeți cel puțin un fișier", true);
        // The server takes requests of at most 2 MB.
        if (chosenFiles.reduce((s, f) => s + f.size, 0) > 1_800_000) return say("Fișierele depășesc 1,8 MB în total. Importați-le pe rând", true);
        const made = await book("POST", "/reges/import", { files: await Promise.all(chosenFiles.map((f) => f.text())) });
        await again();
        say(`Actualizate: ${made.updated}, adăugate: ${made.added}${made.skipped.length ? `, nepotrivite: ${made.skipped.join(", ")}` : ""}${made.generated ? `. Fișier generat la ${roDate(made.generated)}` : ""}`);
      })));
  };

  /** The events of the contract by intervals. */
  const evolution = chosen(async (e) => {
    const events = await book("GET", `/employees/${e.id}/evolution${query({ date: iso(today) })}`);
    below.replaceChildren(el("div", { class: "printout" }, el("h2", {}, `${app.firm.name}: evoluția contractului ${e.contract_number}, ${e.name} ${e.first_name}`),
      printTable(["De la", "Până la", "Zile calendaristice", "Eveniment"], events.map((v) => [roDate(v.from), roDate(v.to), v.days, v.text]))),
      el("div", { class: "bar" }, button("Tipărire", () => print()), cancel(below)));
  });

  /** The addendum of the selected history line, or the termination decision. */
  const lineDocument = async () => {
    const chosenLine = line ?? mine(current).at(-1);
    const made = await book("GET", `/reges/operations/${chosenLine.id}/document${query({ date: iso(today) })}`);
    const body = el("textarea", { rows: 20, cols: 100, "aria-label": "Textul documentului", class: "wide" });
    const printed = el("pre", { class: "printout document" });
    body.value = printed.textContent = made.body;
    body.addEventListener("input", () => { printed.textContent = body.value; });
    below.replaceChildren(el("h2", {}, made.title), el("div", { class: "bar" }, button("Tipărire", () => print()), cancel(below)), body, printed);
  };
  const ids = () => [...ticked];
  // As the reference program: off while the employee has no line in the history.
  const addendum = button("Act adițional / decizie pe linie", () => lineDocument());
  const showHistory = () => {
    addendum.disabled = !current || !mine(current).length;
    if (!current) return history.replaceChildren();
    ticked.clear();
    line = null;
    history.replaceChildren(el("h2", {}, `Istoric: ${current.name} ${current.first_name}`),
      el("div", { class: "bar" }, button("Șterg linia", async () => {
        if (!line) return say("Selectați o linie din istoric", true);
        if (!await ask(`Ștergeți operația „${labelOf(kinds, line.operation)}” din ${roDate(line.recorded)}?`)) return;
        await book("DELETE", `/reges/operations/${line.id}`);
        await again();
      }, { disabled: !mine(current).length })),
      grid([{ title: "Trimit", show: (o) => el("input", { type: "checkbox", "aria-label": `Selectez operația ${o.id}`, onchange: (e) => {
        if (e.target.checked) ticked.add(o.id); else ticked.delete(o.id);
        // A ticked line also marks its employee in the upper table.
        for (const tr of root.querySelector(".grid").querySelectorAll("tbody tr")) if (tr.cells[0].textContent === current.code) tr.classList.toggle("ticked", ticked.size > 0);
      } }) },
        date("Data consemnării", "recorded"), { title: "Tip operație", show: (o) => labelOf(kinds, o.operation) }, { title: "Data efectului", show: (o) => (o.effective ? roDate(o.effective) : "") },
        { title: "Temei", show: (o) => article(o.ground) }, { title: "Stare operație", show: (o) => statusNames[o.status] }, text("Mesaj", "response")], mine(current),
      { remember: (o) => { line = o; }, rowClass: (o) => `reges-${o.status}` }));
  };
  const printRegister = () => below.replaceChildren(el("div", { class: "printout" }, el("h2", {}, `Registrul de evidență a salariaților: ${app.firm.name}`),
    sheet(["Cod", "Nume și prenume", "CNP", "Contract", "Data contract", "Angajat", "Încetat", "Funcția", "COR", "Norma", "Salariu"],
      people.map((e) => [e.code, `${e.name} ${e.first_name}`, e.cnp, e.contract_number, e.contract_date ? roDate(e.contract_date) : "", roDate(e.hired),
        e.last_day ? roDate(e.last_day) : "", e.job, e.cor_code, e.daily_hours, money(e.salary)]))), el("div", { class: "bar" }, button("Tipărire", () => print()), cancel(below)));

  const table = grid([text("Cod", "code"), text("Nume", "name"), text("Prenume", "first_name"), text("CNP", "cnp"), text("Contract număr", "contract_number"),
    { title: "Contract data", show: (e) => (e.contract_date ? roDate(e.contract_date) : "") }, sum("Salariu", "salary"), text("COR", "cor_code")], people,
  { selected: (e) => e.id === current?.id, rowClass: colour, onselect: (e) => { current = e; app.regesEmployee = e.id; below.replaceChildren(); showHistory(); } });
  showHistory();
  // Many commands stand together: a gap after each kind, and the printer on the documents.
  const apart = (node) => { node.classList.add("apart"); return node; };
  const onPaper = (node) => { node.prepend(icon("print")); return node; };
  show(root, "REGES",
    el("p", { class: "note" }, register.connected
      ? "Trimiterea este pornită. „Transmit liniile bifate” le trimite la REGES-ONLINE, iar „Preiau răspunsurile” aduce răspunsul."
      : "Programul nu este conectat la REGES-ONLINE. Generați fișierul de mesaje și operați în portal. ID-urile primite se scriu în Toate câmpurile."),
    el("div", { class: "bar" },
      button("Toate câmpurile", fields), button("Operație nouă", add),
      apart(button("Preluare suspendări", async () => { const n = await book("POST", "/reges/suspensions", {}); await again(); say(`Suspendări preluate: ${n}`); })),
      button("Fișier de mesaje pentru portal", () => (ids().length ? download("/reges/file", { ids: ids() }) : say("Bifați liniile de transmis", true))),
      button("Transmit liniile bifate", () => book("POST", "/reges/send", { ids: ids() })),
      apart(button("Preiau răspunsurile", () => book("POST", "/reges/messages", {}))),
      onPaper(button("Contract individual", chosen((e) => documentWindow(below, e, "contract")))),
      onPaper(addendum),
      onPaper(button("Decizie de încetare", chosen((e) => documentWindow(below, e, "termination")))),
      onPaper(button("Cerere de demisie", chosen((e) => documentWindow(below, e, "resignation")))),
      onPaper(button("Vechime (adeverință)", chosen((e) => documentWindow(below, e, "seniority")))),
      onPaper(button("Decizie nominalizare", chosen((e) => documentWindow(below, e, "reges_decision")))),
      apart(button("Tipărește registrul", printRegister)),
      button("Date de conectare", connection),
      button("Preluare în istoric", async () => {
        const made = await book("POST", "/reges/push", {});
        await again();
        say(`Operații adăugate: ${made.added}${made.missing.length ? `. ${made.missing.join("; ")}` : ""}`, made.missing.length > 0);
      }),
      button("Mesaje primite", () => showMessages(false)),
      button("Mesajele salariatului", chosen(() => showMessages(true))),
      button("Evoluție contract", evolution)),
    people.length ? null : el("p", { class: "note" }, "Nu există contracte individuale de muncă."),
    table, history, below);
}

export const peopleScreens = { incomes, declarations, reges };
