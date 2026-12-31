// The tax pages of the month closing: profit tax or micro income tax.
import { keepFile } from "./saving.js";
import { printRegister, taxNotes, taxTools, yearPage } from "./closing-extra.js";
import { declaration100 } from "./d100.js";
import { declaration101 } from "./d101.js";
import { app, book, button, cents, choice, choose, el, entryGrid, field, grid, guarded, money, monthTitle, open, query, roDate, say, send, short, summed, text, typed, values, withHeaders } from "./ui.js";

const plain = (value) => money(value);

/** Money that the accountant may write over. */
const input = (name, value, locked, label = name) => el("input", { name, class: "cell", value: cents(value) ? value : "", placeholder: "0.00", inputmode: "decimal", disabled: locked, "aria-label": label });

/** Which of the two taxes the company pays; its page is the open one of the two. */
function regimeForm(s, reload) {
  const form = el("form", { class: "form" },
    choice("Regimul de impozitare", "regime", [["profit", "Impozit pe profit"], ["micro", "Impozit pe veniturile microîntreprinderilor"]], s.regime),
    choice("Cota micro (2025)", "micro_rate", [["1", "1%"], ["3", "3%"]], String(s.micro_rate)));
  form.append(el("div", { class: "bar" }, button("Salvez regimul", async () => {
    const v = values(form);
    await book("PUT", "/tax/settings", { ...s, regime: v.regime, micro_rate: Number(v.micro_rate) });
    await reload();
    say("Regimul a fost salvat");
  })));
  return el("details", { class: "regime" }, el("summary", {}, "Regimul de impozitare"), form);
}

/** The month that the closing window shows: the working one, or one that is over. */
export function closingMonth() {
  const { code, month } = app.closingOf ?? {};
  return code === app.firm.code && month < app.closing.month && month >= app.start ? month : app.closing.month;
}

/** The boxes of the reference program beside the tables: the limits of protocol and sponsorship. */
function limits(t) {
  const line = (label, value, bad = false) => el("label", { class: bad ? "bad" : "" }, label, el("output", {}, plain(value)));
  return el("aside", {},
    el("fieldset", {}, el("legend", {}, "Cheltuieli pentru protocol"), line("Suma maximă deductibilă", t.protocol_limit), line("Cheltuieli", t.protocol), line("Cheltuieli nedeductibile", t.protocol_over, cents(t.protocol_over) > 0)),
    el("fieldset", {}, el("legend", {}, "Sponsorizare și mecenat"), line("Suma maximă deductibilă din impozit", t.sponsorship_limit), line("Cheltuieli", t.donations), line("Dedusă din impozit", t.sponsorship)));
}

/** The first line of the page: the day that the calculation starts from. */
function startLine(t, s, reload) {
  const profit = t.regime === "profit";
  if (!profit) return el("p", { class: "note" }, `De la ${roDate(t.from)} până la ${roDate(t.to)}: trimestrul (art. 56 Cod fiscal). Procent impozit pe venit: ${t.rate} %. Nu intră în bază conturile 711, 712, 72, 74, 7584, 765, 761, 781 și 786 (art. 53 Cod fiscal).`);
  const since = field("Data de la care începe calcularea impozitului pe profit", "since", t.from, { type: "date", disabled: !s || t.validated, onchange: guarded(async (e) => {
    // 1 January is the rule, so it is not kept: the next year would start from an old date.
    const day = e.target.value.endsWith("-01-01") ? "" : e.target.value;
    await book("PUT", "/tax/settings", { ...s, since: day || null });
    await reload();
  }) });
  return el("div", { class: "bar since" }, since, el("span", { class: "note" }, `până la ${roDate(t.to)}, cota ${t.rate} %`));
}

/** The results of the reference program: what is computed stands in grey boxes, the rest is typed. */
function results(t, locked) {
  const profit = t.regime === "profit";
  const shown = (label, name, value, strong = false) => el("label", { class: strong ? "strong" : "" }, label, el("output", { name }, plain(value)));
  const typedIn = (label, key, value = t.input[key]) => field(label, key, cents(value ?? "0") ? short(value) : "", { inputmode: "decimal", disabled: locked, placeholder: key === "sponsorship" ? "calculat" : "0.00" });
  // No bonus is given from the year 2026; one already typed still shows, so it can be taken out.
  const bonus = t.from < "2026" || cents(t.input.bonus) ? [typedIn("Valoare bonificație", "bonus")] : [];
  const boxes = profit ? [
    shown("Profit brut", "gross", t.gross_profit), typedIn("Pierdere din anii / perioada prec.", "losses"), typedIn("Rezerva legală", "reserve"),
    // A loss stands as it is, as the tax that is taken back follows from it.
    shown("Profit impozabil", "base", cents(t.gross_profit) < 0 ? t.gross_profit : t.base, true), shown("Impozit pe profit", "tax", t.tax_shown, true), shown("Impozit pe profit contabilizat", "booked", t.booked),
    typedIn("Sumă dedusă din impozit", "tax_deduction"), typedIn("Ch. cu sponsorizări deductibile", "sponsorship"), shown("Impozit pe profit de înregistrat", "due", t.due, true),
    ...(cents(t.losses_used) ? [shown("Pierdere recuperată (cel mult 70%, art. 31)", "losses_used", t.losses_used)] : []), ...bonus]
    : [typedIn("Sumă deductibilă", "base_deduction"), shown("Bază impozabilă", "base", t.base), shown("Impozit pe venit", "tax", t.tax_shown, true),
      typedIn("Sumă dedusă din impozit", "tax_deduction"), shown("Impozit pe venit contabilizat", "booked", t.booked), shown("Impozit pe venit de înregistrat", "due", t.due, true), ...bonus];
  return el("form", { class: "tax-results" }, ...boxes);
}

async function calculation(content, reload, month) {
  const past = month !== app.closing.month;
  const note = el("div");
  const [t, settings] = await Promise.all([book("GET", `/tax${query({ month })}`), past ? null : book("GET", "/tax/settings")]);
  const profit = t.regime === "profit";
  const locked = t.validated || past;
  const left = (r) => ((cents(r.turnover) - cents(r.excluded)) / 100).toFixed(2);
  const table = (income, account, title, excluded, rows = t.rows.filter((r) => r.income === income), fixed = false) => {
    const total = (pick) => plain((rows.reduce((s, r) => s + cents(pick(r)), 0) / 100).toFixed(2));
    return el("div", {}, title && el("h2", {}, title), grid([text(account, "account"), text("Denumire", "name"), summed("Rulaj", (r) => r.turnover, () => total((r) => r.turnover)),
      // The booked tax is an expense that cannot be deducted, and nothing about it is typed.
      { title: excluded, num: true, show: (r) => (r.tax || fixed || locked ? plain(r.excluded) : input(`x_${r.account}`, r.excluded, locked, `${excluded} ${r.account}`)), total: () => total((r) => r.excluded) },
      summed("Sumă impozabilă", left, () => total(left))], rows, { total: rows }));
  };
  const form = results(t, locked);
  const tables = el("div", { class: "tax-page" }, el("div", {}, profit ? table(false, "Cont cheltuieli", "", "Sumă nedeductibilă") : null, table(true, profit ? "Cont venituri" : "Cont", profit ? "" : "Venituri", "Sumă neimpozabilă"),
    t.additions.length ? table(true, "Cont", "Se adaugă la venituri (art. 53 alin. (2) Cod fiscal)", "Sumă neimpozabilă", t.additions, true) : null), profit ? limits(t) : null);
  // Items treated as income or expense that are not on classes 6 and 7.
  const added = el("div");
  const addRow = (row = { name: "", income: false, amount: "0.00" }) => {
    const line = el("div", { class: "bar manual" }, field("Denumire rând adăugat", "row_name", row.name, { disabled: locked }),
      choice("Fel", "row_kind", [["expense", "Cheltuială"], ["income", "Venit"]], row.income ? "income" : "expense"),
      field("Suma", "row_amount", cents(row.amount) ? short(row.amount) : "", { inputmode: "decimal", disabled: locked }),
      button("Elimin rândul", () => line.remove(), { disabled: locked }));
    added.append(line);
  };
  t.input.manual.forEach(addRow);
  const save = async () => {
    const v = values(form);
    const excluded = Object.fromEntries([...tables.querySelectorAll("input[name]")].map((i) => [i.name.slice(2), typed(i.value)]));
    await book("PUT", "/tax/input", {
      ...t.input, excluded, ...Object.fromEntries(["losses", "reserve", "base_deduction", "tax_deduction", "bonus"].filter((key) => key in v).map((key) => [key, typed(v[key])])),
      sponsorship: v.sponsorship ? typed(v.sponsorship) : null,
      manual: [...added.querySelectorAll(".manual")].map((line) => values(line)).filter((m) => m.row_name)
        .map((m) => ({ name: m.row_name, income: m.row_kind === "income", amount: typed(m.row_amount) })),
    });
  };
  const account = profit ? "691 = 4411" : "698 = 4418";
  content.append(startLine(t, settings, reload));
  if (!past) await taxNotes(content, locked, reload);
  const actions = el("div", { class: "bar" },
    button("_Validez", async () => { await save(); await book("POST", "/closing/tax", {}); await reload(); say(`Impozitul a fost înregistrat (${account})`); }, { disabled: locked, class: "main" }),
    button(profit ? "Registru..." : "Tipărire...", () => printRegister(month)),
    button("N._C.", async () => note.replaceChildren(el("h2", {}, "Nota contabilă"), entryGrid(withHeaders(await book("GET", `/closing/tax${query({ month })}`)))), { disabled: !t.validated }),
    button("_Devalidez", async () => { await book("DELETE", "/closing/tax"); await reload(); }, { disabled: !t.validated || past }),
    button("Recalculez", async () => { await save(); await reload(); }, { disabled: locked }),
    ...(past ? [] : [button("Adaug venit / cheltuială", () => addRow(), { disabled: locked, title: "Venit sau cheltuială în afara claselor 6 și 7" })]));
  content.append(tables, added, form, note, ...(past ? [] : [regimeForm(settings, reload)]),
    el("p", { class: "note" }, "Impozitul minim pe cifra de afaceri (peste 50 de milioane de euro) nu se calculează."));
  await taxTools(content, () => form.querySelector("[name=bonus]"), locked, month);
  return actions;
}

async function posted(path, body) {
  const response = await send(`/api/companies/${app.firm.code}${path}`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
  if (!response.ok) throw new Error((await response.json().catch(() => null))?.error ?? `Eroare ${response.status}`);
  return [/filename="([^"]+)"/.exec(response.headers.get("Content-Disposition") ?? "")?.[1] ?? "declaratie.xml", response];
}

/** The declaration that the server makes from the posted data. */
export async function made(path, body) {
  const [name, response] = await posted(path, body);
  return { name, xml: await response.text() };
}

/** Saves a file that the server makes from the posted data. */
export async function download(path, body) {
  const [name, response] = await posted(path, body);
  await keepFile(await response.blob(), name);
}

/** The page of the month closing that is not the closing itself. What it gives back are the
 * buttons for the foot of the window. */
export async function taxPages(content) {
  const month = closingMonth();
  const year = Number(month.slice(0, 4));
  const reload = async () => { await choose(app.firm); await open("closing"); };
  if (app.closingTab === "tax") return calculation(content, reload, month);
  if (app.closingTab === "d392") await yearPage(content, year);
  else if (app.closingTab === "d101") await declaration101(content, year);
  else await declaration100(content, month);
  return null;
}

/** The list of months of the reference program, from the first one of the books to the working one. */
function monthList() {
  const months = [];
  for (let [y, m] = app.start.split("-").map(Number), at = app.start; at <= app.closing.month; at = `${y}-${String(m).padStart(2, "0")}`) {
    months.push(at);
    if (++m > 12) { m = 1; y += 1; }
  }
  const list = choice("Luna", "closing_month", months.reverse().map((m) => [m, monthTitle(m).toLowerCase()]), closingMonth());
  list.addEventListener("change", guarded(async (e) => {
    e.stopPropagation();
    app.closingOf = { code: app.firm.code, month: e.target.value };
    await open("closing");
  }));
  return list;
}

/** The month and the bar of pages, over every page of the closing. */
export async function closingBar() {
  const month = closingMonth();
  const quarterEnd = Number(month.slice(5)) % 3 === 0;
  const december = month.endsWith("-12");
  const profit = (await book("GET", `/tax/regime${query({ month })}`)) === "profit";
  // The pages of the reference program, in its order; that of the tax which the company does not pay is shut.
  // The exchange differences are a screen of their own.
  // A page that is shut says why.
  const quarterly = "Se calculează în martie, iunie, septembrie și decembrie";
  const tabs = [["close", "Închidere lună", true], [profit ? "tax" : "", "Impozit pe profit", profit && quarterEnd, profit ? quarterly : "Societatea plătește impozit pe venit"],
    [profit ? "" : "tax", "Impozit pe venit", !profit && quarterEnd, profit ? "Societatea plătește impozit pe profit" : quarterly],
    ["d100", "Declarația 100", true], ["d101", "Declarația 101", december && profit, profit ? "Se completează în luna decembrie" : "Numai la impozitul pe profit"],
    ["d392", "Declarația 392/700", december, "Se completează în luna decembrie"], ["fx", "Calcul diferențe de curs", true]];
  return [el("div", { class: "closing-month" }, monthList()), el("div", { class: "bar" }, ...tabs.map(([key, label, usable, why]) => button(label, async () => {
    if (key === "fx") return open("revaluation");
    app.closingTab = key;
    await open("closing");
  }, { "aria-pressed": String(key === (app.closingTab ?? "close")), disabled: !usable, title: usable ? undefined : why })))];
}
