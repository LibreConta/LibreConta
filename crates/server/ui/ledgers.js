// The reports on accounts: the balance, the sheet of an account, the general ledger and the journal.
import { panel } from "./common.js";
import { docHead } from "./goods.js";
import { printSheet, table as printed_ } from "./panel.js";
import { boxes, openSheet, periodFields, periodOf, pick, spanOf } from "./report.js";
import { amount, answered, app, ask, book, button, cents, check, choice, date, el, field, grid, guarded, kinds, money, monthTitle, nameOf, open, query, quickSearch, refused, roDate, say, screens, show, summed, text, values, withHeaders } from "./ui.js";

const activityPick = (activities, value) => pick("Activitate", "activity", "Toate activitățile", activities.map((a) => [String(a.id), a.name]), value);

const series = [["initial", "Solduri inițiale an"], ["opening", "Solduri inițiale perioadă"], ["prior", "Sume precedente"], ["current", "Rulaje perioadă"],
  ["year", "Total rulaje (de la începutul anului)"], ["total", "Sume totale"], ["final", "Solduri finale"]];
const BALANCE = "libreconta.balance";
const lastBalance = () => { try { return JSON.parse(localStorage.getItem(BALANCE) ?? "{}"); } catch { return {}; } };

/** What the reference program asks before it shows the balance. The answers are proposed again the next time. */
function askBalance(root, currencies, activities) {
  const span = spanOf(root);
  const o = { initial: true, prior: true, current: true, total: true, final: true, ...lastBalance() };
  return new Promise((resolve, reject) => {
    const accounts = (name, of) => Array.from({ length: 8 }, (_, at) => el("input", { name: `${name}${at}`, list: "account-list", autocomplete: "off", "aria-label": `Contul ${at + 1}`, value: of[at] ?? "" }));
    const when = el("div", {});
    const dates = () => when.replaceChildren(periodFields(span, dates));
    dates();
    const listed = (o.with || o.without || "").split(" ").filter(Boolean);
    const only = el("fieldset", {}, el("legend", {},
      ...[["with", "Cu"], ["without", "Fără"]].map(([value, label]) => el("label", { class: "check" }, el("input", { type: "radio", name: "side", value, checked: (o.without ? "without" : "with") === value }), label)),
      " analitice pentru conturile:"), ...accounts("only", listed));
    const form = el("form", { class: "balance" },
      el("div", { class: "series" }, ...series.map(([key, label]) => check(label, key, o[key]))), when,
      check("Analitică", "analytic", o.level === "analytic"), only,
      check("Sumare ct. sintetice de gradul II la ct. sintetice de gradul I", "grade1", o.level === "grade1"),
      check("Inclusiv conturi din afara bilanțului", "off_balance", o.off_balance),
      ...(currencies.length ? [choice("Monedă", "currency", [["", "Lei"], ...currencies.map((c) => [c, c])], "")] : []),
      ...(activities.length ? [activityPick(activities, ""), check("Defalcată pe activități", "by_activity")] : []));
    let answered = false;
    const accept = () => {
      const v = values(form);
      const names = Array.from({ length: 8 }, (_, at) => v[`only${at}`]).filter(Boolean).join(" ");
      const side = form.querySelector("[name=side]:checked").value;
      const kept = { ...Object.fromEntries(series.map(([key]) => [key, v[key]])), level: v.grade1 ? "grade1" : v.analytic ? "analytic" : "synthetic",
        with: side === "with" ? names : "", without: side === "without" ? names : "", off_balance: v.off_balance };
      if (!series.some(([key]) => v[key])) return say("Alegeți cel puțin o serie de egalități", true);
      localStorage.setItem(BALANCE, JSON.stringify(kept));
      answered = true;
      dialog.close();
      resolve({ ...kept, currency: v.currency ?? "", activity: v.activity ?? "", by_activity: v.by_activity ?? false });
    };
    const dialog = panel("Balanțe", form, el("div", { class: "bar" }, button("_Accept", accept, { class: "main" }), button("_Renunț", () => dialog.close())));
    dialog.addEventListener("close", () => { if (!answered) reject(refused); });
    form.addEventListener("submit", (e) => { e.preventDefault(); accept(); });
  });
}

async function balance(root) {
  const { win } = root;
  const { menu } = win.given;
  const span = spanOf(root);
  const [currencies, activities] = await Promise.all([book("GET", "/book-currencies"), book("GET", "/groups/activities")]);
  // Every opening from the menu asks again; a window that is only drawn anew does not.
  if (menu || !win.balance) {
    win.balance = await askBalance(root, currencies, activities);
    answered(win);
  }
  const o = win.balance;
  const title = `Balanța de verificare de la ${roDate(span.from)} până la ${roDate(span.to)}`;
  const buttons = (table) => el("div", { class: "bar" }, button("_Tipărire", () => print()),
    button("Opțiuni", async () => { win.balance = await askBalance(root, currencies, activities); await open("balance"); }), quickSearch(() => table));
  // One activity is chosen, or all of them are split; the split of a single one is the same.
  const split = o.by_activity && !o.activity;
  const data = await book("GET", `/trial-balance${query({ ...span, level: o.level, with: o.with, without: o.without, off_balance: o.off_balance, currency: o.currency, by_activity: split, ...(o.activity ? { activity: o.activity } : {}) })}`);
  const pair = (key) => [summed("Debitoare", (r) => r[key].debit, (t) => t[key].debit), summed("Creditoare", (r) => r[key].credit, (t) => t[key].credit)];
  const groups = series.filter(([key]) => o[key]);
  const headers = el("tr", { class: "groups" }, el("th", { colspan: split ? 4 : 3 }), ...groups.map(([, name]) => el("th", { colspan: 2 }, name)));
  // The account and its name stay in sight while the amounts scroll sideways.
  const table = grid([{ title: "Cont", class: "pinned", show: (r) => (r.activity ? `${r.account} (${r.activity})` : r.account) }, ...(split ? [text("Activitate", "activity")] : []), { ...text("Denumire", "name"), class: "pinned named", tip: (r) => r.name }, text("Tip", "function"), ...groups.flatMap(([key]) => pair(key))], data.rows,
    { headers, total: data.totals, rowClass: (r) => (r.detail ? "detail" : "") });
  const uneven = data.mixed_entries && !o.off_balance && !o.currency && !o.activity
    ? "Balanța nu este egală: există articole între conturi din bilanț și din afara bilanțului. Alegeți din Opțiuni „Inclusiv conturi din afara bilanțului”."
    : o.currency ? `Sumele în ${o.currency} nu sunt egale: un articol are altă monedă pe celălalt cont, sau un sold inițial este doar pe conturile ținute în valută.` : "Balanța nu este egală.";
  table.classList.add("striped");
  const what = [o.currency && `în ${o.currency}`, o.activity && `activitatea ${activities.find((a) => String(a.id) === o.activity)?.name ?? ""}`].filter(Boolean);
  show(root, [title, ...what].join(", "), buttons(table), !data.balanced && el("p", { class: o.currency ? "note" : "bad" }, uneven),
    (split || o.activity) && el("p", { class: "note" }, "Pe activități sunt numai operațiunile de la 1 ianuarie; soldurile de la începutul anului nu au activitate."), table);
}

const one = (v) => (cents(v.debit) ? [v.debit, "D"] : cents(v.credit) ? [v.credit, "C"] : ["0.00", ""]);
const balanceText = (v) => `${money(one(v)[0])} ${one(v)[1]}`;

/** "Fișe conturi": the accounts at the top, the period beside them, the entries of the chosen one below. */
async function sheet(root) {
  const { win } = root;
  const span = spanOf(root);
  const { account } = win.given;
  win.given = {};
  const o = (win.sheet = { counterpart: "", kind: "", currency: "", per_document: false, form: "standard", ...(account ? { form: win.sheet?.form ?? "standard" } : win.sheet),
    account: account ?? win.sheet?.account ?? app.accounts[0]?.symbol });
  const again = () => screens.sheet(root);
  let printout = null;
  const body = el("div", { class: "entries" });
  const against = el("span", { class: "narrow" });
  const counterparts = el("span", {});
  const box = field("Cont", "account", o.account, { list: "account-list" });
  const name = el("output", { class: "named" });
  const currency = el("span", {});
  let table = null;

  const lines = async () => {
    const found = await book("GET", `/currency-sheet${query({ ...span, account: o.account })}`);
    if (!found.currencies.includes(o.currency)) o.currency = "";
    currency.replaceChildren(pick("Monedă", "book_currency", "Lei", found.currencies.map((c) => [c, c]), o.currency));
    if (o.currency) {
      const data = await book("GET", `/currency-sheet${query({ ...span, account: o.account, currency: o.currency })}`);
      const side = (value) => (cents(value) ? (cents(value) > 0 ? "D" : "C") : "");
      const size = (value) => money((Math.abs(cents(value)) / 100).toFixed(2));
      const added = (key) => (data.lines.reduce((all, l) => all + cents(l[key]), 0) / 100).toFixed(2);
      const sum = (title, key) => summed(title, (r) => r[key], (t) => t[key]);
      table = grid([date("Data", "date"), text("Nr. doc.", "document"), text("Explicație", "explanation"), text("Cont", "account"), text("Cont corespondent", "counterpart"), text("Curs", "rate"),
        sum("Debit", "debit"), sum("Credit", "credit"), { title: "Sold", num: true, show: (l) => size(l.balance) }, { title: "D/C", show: (l) => side(l.balance) }],
      data.lines, { total: { debit: added("debit"), credit: added("credit") } });
      name.value = app.accounts.find((a) => a.symbol === o.account)?.name ?? "";
      against.replaceChildren();
      counterparts.replaceChildren();
      printout = () => printSheet(...ledgerSheet(o.currency, o.account, name.value, data.opening, data.lines, []));
      return body.replaceChildren(el("div", { class: "above" }, boxes([`Sold inițial, ${o.currency}:`, `${size(data.opening)} ${side(data.opening)}`])), table);
    }
    const s = await book("GET", `/account-sheet${query({ ...span, account: o.account, counterpart: o.counterpart, kind: o.kind, per_document: o.per_document })}`);
    name.value = s.name;
    const direct = (l) => (l.on_synthetic ? "direct" : "");
    if (o.form === "t") {
      const t = [date("Data", "date"), text("Nr. doc.", "document"), text("Cont corespondent", "counterpart"), summed("Suma", (l) => (cents(l.debit) ? l.debit : l.credit))];
      const half = (title, key) => el("div", {}, el("h2", {}, title), grid(t, s.lines.filter((l) => cents(l[key])), { rowClass: direct }));
      const halves = [half("Debit", "debit"), half("Credit", "credit")];
      table = halves[0].querySelector(".grid");
      body.replaceChildren(opening(s), el("div", { class: "pair" }, ...halves));
    } else {
      table = grid(standard, s.lines, { rowClass: direct });
      body.replaceChildren(opening(s), table);
    }
    if (!o.counterpart) o.against = [...new Set(s.lines.map((l) => l.counterpart))].sort((a, b) => a.localeCompare(b));
    counterparts.replaceChildren(pick("Cont corespondent", "counterpart", "Toate conturile", o.against.map((a) => [a, a]), o.counterpart, { onchange: guarded(async (e) => { e.stopPropagation(); o.counterpart = e.target.value; await lines(); }) }));
    against.replaceChildren(boxes(["Debit", money(s.turnover.debit)], ["Credit", money(s.turnover.credit)], ["Sold", balanceText(s.closing)]));
    printout = () => printSheet(...leiSheet(s));
  };
  const signed = (v) => ((cents(v.debit) - cents(v.credit)) / 100).toFixed(2);
  const leiSheet = (s) => ledgerSheet("Lei", s.account, s.name, signed(s.opening), s.lines.map((l) => ({ ...l, balance: signed(l.balance) })),
    [`Debit precedent: ${money(s.prior.debit)} | Credit precedent: ${money(s.prior.credit)}`]);
  /** The ledger of the account as it is printed: whose it is, of what and when, then the lines. */
  const ledgerSheet = (unit, account, title, openingSum, rows, before) => {
    const balance = (value) => `${money((Math.abs(cents(value)) / 100).toFixed(2))}${cents(value) ? (cents(value) > 0 ? " D" : " C") : ""}`;
    const added = (key) => money((rows.reduce((all, l) => all + cents(l[key]), 0) / 100).toFixed(2));
    const closing = rows.at(-1)?.balance ?? openingSum;
    return [...docHead(`Fișa contului - ${unit} -`, "", "", [`De la ${roDate(span.from)} până la ${roDate(span.to)}`, `Contul ${account} ${title}`, ...before, `Sold inițial: ${balance(openingSum)}`]),
      printed_(["Data", "Nr. doc.", "Explicație", "Cont corespondent", "Sume debitoare", "Sume creditoare", "Sold"],
        [...rows.map((l) => [roDate(l.date), l.document, l.explanation, l.counterpart, money(l.debit), money(l.credit), balance(l.balance)]),
          ["", "", "Rulaj total", "", added("debit"), added("credit"), ""]]),
      el("p", {}, `Sold final: ${balance(closing)}`)];
  };
  const opening = (s) => el("div", { class: "above" }, boxes([`Sold inițial${{ D: " debitor", C: " creditor" }[one(s.opening)[1]] ?? ""}:`, money(one(s.opening)[0])]));
  const standard = [date("Data", "date"), text("Nr. doc.", "document"), text("Explicație", "explanation"), text("Cont", "account"), text("Cont corespondent", "counterpart"),
    summed("Debit", (l) => l.debit), summed("Credit", (l) => l.credit), summed("Sold", (l) => one(l.balance)[0]), { title: "D/C", show: (l) => one(l.balance)[1] }];

  // The arrow keys go through the accounts faster than their sheets come.
  let waiting = 0;
  const accounts = grid([text("Simbol", "symbol"), text("Denumire", "name"), text("Tip", "function")], app.accounts, {
    aside: true, selected: (a) => a.symbol === o.account,
    onselect: (a) => {
      Object.assign(o, { account: a.symbol, counterpart: "", currency: "" });
      box.querySelector("input").value = a.symbol;
      clearTimeout(waiting);
      waiting = setTimeout(guarded(lines), 90);
    } });
  box.addEventListener("change", guarded(async (e) => { e.stopPropagation(); Object.assign(o, { account: e.target.value.trim(), counterpart: "", currency: "" }); await again(); }));
  // What narrows the sheet stands together, the list of the counterpart account too.
  const asked = el("div", { class: "queried" }, periodFields(span, again), currency, pick("Tipul", "kind", "Toate tipurile", kinds.map((k) => [k, k]), o.kind), counterparts, check("Cumulare pe document", "per_document", o.per_document));
  asked.addEventListener("change", guarded(async (e) => {
    const key = { book_currency: "currency", kind: "kind", per_document: "per_document" }[e.target.name];
    if (!key) return;
    o[key] = e.target.type === "checkbox" ? e.target.checked : e.target.value;
    await lines();
  }));
  const everyAccount = async () => {
    if (!(await ask("Se pregătesc fișele tuturor conturilor. Poate dura câteva minute. Continuați?", true))) return;
    const used = (await book("GET", `/trial-balance${query({ ...span, level: "synthetic", with: "", without: "", off_balance: true })}`)).rows;
    // An account of grade 1 that sums accounts of grade 2 has a sheet of its own, as in the reference program.
    const wanted = new Set(used.map((row) => row.account));
    for (const symbol of [...wanted]) if (symbol.length === 4 && app.accounts.some((a) => a.symbol === symbol.slice(0, 3))) wanted.add(symbol.slice(0, 3));
    const sheets = [];
    const printed = [];
    for (const account of [...wanted].sort()) {
      const s = await book("GET", `/account-sheet${query({ ...span, account, counterpart: "", kind: "", per_document: o.per_document })}`);
      sheets.push(el("section", {}, el("h2", {}, `${s.account} ${s.name}: sold inițial ${balanceText(s.opening)}, sold final ${balanceText(s.closing)}`), grid(standard, s.lines)));
      printed.push(el("section", {}, ...leiSheet(s)));
    }
    show(root, "Fișele tuturor conturilor", el("div", { class: "bar" }, button("_Tipărire", () => printSheet(...printed)), button("_Înapoi", again)), ...sheets);
  };
  await lines();
  show(root, "Fișe conturi",
    el("div", { class: "card" }, el("div", { class: "accounts" }, accounts, el("div", { class: "chosen" }, box, name)), asked, el("div", { class: "side" })),
    el("div", { class: "bar even" }, ...[["standard", "Standard"], ["t", "În forma T"]].map(([key, label]) => button(label, async () => { o.form = key; await again(); }, { "aria-pressed": String(o.form === key) }))),
    against, body,
    el("div", { class: "bar" }, button("_Tipărire", () => printout()), button("Ti_părire toate", everyAccount)));
  accounts.model.sight();
}

async function ledger(root, options = {}) {
  const span = spanOf(root);
  const o = (root.win.ledger = { account: "", synthetic: false, view: "account", ...root.win.ledger, ...options });
  const data = await book("GET", `/general-ledger${query({ ...span, account: o.view === "account" ? "" : o.account, synthetic: o.synthetic })}`);
  const again = (v) => screens.ledger(root, { account: v.account ?? o.account, synthetic: v.synthetic ?? o.synthetic });
  const tick = check("Cumulare pe sintetice", "synthetic", o.synthetic);
  if (o.view === "months") {
    const rows = data.flatMap((a) => [
      { account: a.account, name: a.name, month: "Sold inițial", detail: "", debit: "0.00", credit: "0.00", balance: a.opening },
      ...a.months.map((m) => ({
        account: a.account, name: "", month: m.month, debit: m.turnover.debit, credit: m.turnover.credit, balance: m.balance,
        detail: [...Object.entries(m.debit).map(([c, v]) => `D/${c} ${money(v)}`), ...Object.entries(m.credit).map(([c, v]) => `C/${c} ${money(v)}`)].join("; "),
      }))]);
    const table = grid([text("Cont", "account"), text("Denumire", "name"), text("Luna", "month"), text("Conturi corespondente", "detail"),
      summed("Rulaj D", (r) => r.debit), summed("Rulaj C", (r) => r.credit), summed("Sold D", (r) => r.balance.debit), summed("Sold C", (r) => r.balance.credit)], rows);
    return show(root, "Cartea Mare",
      periodOf(root, again, field("Cont", "account", o.account, { list: "account-list", placeholder: "Toate conturile" }),
        tick, button("_Tipărire", () => print()), button("Un singur cont", () => screens.ledger(root, { view: "account", account: "" })), quickSearch(() => table)), table);
  }
  // The account asked for, else its first analytic, else the first one that moved.
  const current = data.find((a) => a.account === o.account) ?? data.find((a) => o.account && a.account.startsWith(`${o.account}.`))
    ?? data.find((a) => a.months.length) ?? data[0];
  const add = (list) => (list.reduce((s, v) => s + cents(v), 0) / 100).toFixed(2);
  const kindOf = (a) => app.accounts.find((x) => x.symbol === a.account)?.function ?? "";
  const balanceOf = (label, a, v) => {
    const creditor = cents(v.credit) ? true : !cents(v.debit) && kindOf(a) === "P";
    return [`${label} ${creditor ? "creditor" : "debitor"}:`, money(creditor ? v.credit : v.debit)];
  };
  /** One account: its counterparts of the whole period on each side. */
  const halves = (a) => {
    const side = (title, key, label) => {
      const totals = new Map();
      for (const m of a.months) for (const [other, value] of Object.entries(m[key])) totals.set(other, (totals.get(other) ?? 0) + cents(value));
      const rows = [...totals].sort(([x], [y]) => x.localeCompare(y)).map(([other, value]) => ({ other, value: (value / 100).toFixed(2) }));
      return el("div", {}, el("h2", {}, title), grid([text("Cont coresp.", "other"), summed("Suma", (r) => r.value)], rows), boxes([label, money(add(a.months.map((m) => m.turnover[key])))]));
    };
    return el("div", { class: "pair" }, side("Debit", "debit", "Rulaj debitor:"), side("Credit", "credit", "Rulaj creditor:"));
  };
  const section = (a) => el("section", {}, el("h2", {}, `Cont ${a.account} ${a.name}, tip ${kindOf(a)}`), boxes(balanceOf("Sold inițial", a, a.opening)), halves(a), boxes(balanceOf("Sold final", a, a.closing)));
  const everyAccount = () => show(root, "Cartea Mare, toate conturile",
    el("div", { class: "bar" }, button("_Tipărire", () => print()), button("_Înapoi", () => screens.ledger(root))),
    el("p", { class: "note" }, `De la ${roDate(span.from)} până la ${roDate(span.to)}.`), ...data.map(section));
  tick.addEventListener("change", guarded((e) => screens.ledger(root, { synthetic: e.target.checked, account: "" })));
  const chosen = choice("Cont", "account", data.map((a) => [a.account, `${a.account} ${a.name}`]), current?.account);
  chosen.append("Tip", el("output", {}, current ? kindOf(current) : ""));
  show(root, "Cartea Mare",
    periodOf(root, again, chosen, button("_Tipărire", () => print()), button("Tipărire pentru toate conturile", everyAccount, { disabled: !data.length }),
      button("Toate conturile, pe luni", () => screens.ledger(root, { view: "months", account: "" }))),
    ...(current ? [el("div", { class: "above" }, boxes(balanceOf("Sold inițial", current, current.opening)), tick), halves(current), el("div", { class: "above" }, boxes(balanceOf("Sold final", current, current.closing)))]
      : [el("p", { class: "note" }, "Nu există conturi cu sold sau rulaj în perioada aleasă.")]));
}

/** Entries with the same key in one, with the sum of their amounts. */
const totalled = (list, key) => [...list.reduce((groups, e) => {
  const same = groups.get(key(e));
  if (same) same.amount = ((cents(same.amount) + cents(e.amount)) / 100).toFixed(2);
  else groups.set(key(e), { ...e });
  return groups;
}, new Map()).values()];

async function journal(root, options = {}) {
  const span = spanOf(root);
  const o = (root.win.journal = { kind: "", off_balance: false, by_document: false, ...root.win.journal, ...options });
  const [activities, projects] = await Promise.all(["/groups/activities", "/groups/projects"].map((p) => book("GET", p)));
  const marked = new Map(projects.length ? await book("GET", `/entry-projects${query(span)}`) : []);
  const found = o.activity
    ? (await book("GET", `/activity-journal${query({ ...span, activity: o.activity })}`)).map((e) => ({ ...e, amount: e.share }))
    : await book("GET", `/journal${query({ ...span, kind: o.kind, off_balance: o.off_balance })}`);
  const entries = o.project ? found.filter((e) => marked.get(e.id) === Number(o.project)) : found;
  const sum = (entries.reduce((s, r) => s + cents(r.amount), 0) / 100).toFixed(2);
  // A compound entry has its line with "%", as in the list of entries.
  const rows = o.by_document ? totalled(entries, (e) => [e.date, e.document, e.debit, e.credit].join("|")) : o.activity ? entries : withHeaders(entries);
  let selected = null;
  const note = el("div", { class: "holder" });
  const synthetic = (account) => account.split(".")[0];
  // The printed journal and its summaries, with their own head, as in the reference program.
  const signed = () => el("p", {}, "Întocmit,");
  const paper = (title, ...content) => printSheet(...docHead(title, "", "", [`Perioada ${roDate(span.from)} - ${roDate(span.to)}`]), ...content, signed());
  const total = (list) => money((list.reduce((s, e) => s + cents(e.amount), 0) / 100).toFixed(2));
  /** The rows with a total after each day; `cells` gives the line of one row. */
  const byDays = (list, cells, width) => [...new Set(list.map((e) => e.date))].flatMap((day) => {
    const lines = list.filter((e) => e.date === day);
    // A line with `%` sums its lines, which already count.
    const sum_ = total(lines.filter((e) => !e.header));
    return [...lines.map(cells), ["", "", `Total pe ${roDate(day)}`, ...Array(width - 5).fill(""), sum_, sum_]];
  });
  const printJournal = () => {
    let number = 0;
    const cells = (e) => [e.line ? "" : (number += 1), roDate(e.date), e.explanation, e.document, e.debit, e.credit,
      e.debit ? money(e.amount) : "", e.credit ? money(e.amount) : "", e.kind];
    const months = [...new Set(rows.map((e) => e.date.slice(0, 7)))];
    paper("Registru jurnal", ...months.map((month) => {
      const lines = rows.filter((e) => e.date.startsWith(month));
      const sum_ = total(lines.filter((e) => !e.header));
      return printed_(["Nr. crt.", "Data", "Explicație", "Nr. doc.", "Cont debitor", "Cont creditor", "Debit", "Credit", "Tip"],
        [...byDays(lines, cells, 8).map((line) => [...line, ...Array(9 - line.length).fill("")]), ["", "", `Total ${monthTitle(month)}`, "", "", "", sum_, sum_, ""]]);
    }));
  };
  const centralise = (title, key, heads, sheet) => {
    const groups = totalled(entries.map((e) => ({ ...e, debit: synthetic(e.debit), credit: synthetic(e.credit) })), key)
      .sort((a, b) => key(a).localeCompare(key(b)));
    note.replaceChildren(el("h2", {}, title), grid([...heads, amount("Suma", (e) => e.amount, () => sum)], groups, { total: {} }),
      el("div", { class: "bar" }, button("Tipărire centralizator", () => paper("Registru jurnal", el("h2", {}, title), sheet(groups)))));
  };
  const flat = (groups) => printed_(["Nr. crt.", "Cont debitor", "Cont creditor", "Suma"],
    [...groups.map((e, i) => [i + 1, e.debit, e.credit, money(e.amount)]), ["", "", "Total", total(groups)]]);
  const dated = (groups) => {
    let number = 0;
    return printed_(["Nr. crt.", "Data", "Cont debitor", "Cont creditor", "Debit", "Credit"],
      [...[...new Set(groups.map((e) => e.date))].flatMap((day) => {
        const lines = groups.filter((e) => e.date === day);
        return [...lines.map((e) => [(number += 1), roDate(e.date), e.debit, e.credit, money(e.amount), money(e.amount)]),
          ["", "", `Total pe ${roDate(day)}`, "", total(lines), total(lines)]];
      }), ["", "", "Total", "", total(groups), total(groups)]]);
  };
  const card = async (side) => {
    const account = selected && (selected[side] || entries.find((e) => e.id === selected.id)?.[side]);
    return account && account !== "%" ? openSheet(account, span) : say("Selectați o linie", true);
  };
  // The column and the choice of the projects are there once a project exists.
  const projectColumn = { title: "Proiect", show: (e) => (e.header ? "" : nameOf(projects, marked.get(e.id))) };
  const projectPick = () => pick("Proiect", "project", "Toate proiectele", projects.map((p) => [String(p.id), p.name]), o.project);
  // The columns in the order of the reference program; `auto` has the letters of `journal_origin.rs`.
  const given = activities.length ? await book("GET", `/entry-activities${query(span)}`) : [];
  const table = grid([date("Data", "date"), text("Explicație", "explanation"), text("Cont debit", "debit"), text("Cont credit", "credit"), amount("Suma", (e) => e.amount, () => sum),
    { ...text("Automat", "auto"), hint: "Generat automat. A: document, casă sau bancă; S: închiderea stocurilor; I: alte închideri și reevaluarea; X: alt articol făcut de program; gol: scris de mână" },
    text("Nr. document", "document"), text("Tip", "kind"),
    ...(activities.length ? [{ title: "Activitate", show: (e) => (e.header ? "" : nameOf(activities, given.find(([entry]) => entry === e.id)?.[1])) }] : []),
    ...(projects.length ? [projectColumn] : [])],
  rows, { total: {}, remember: (e) => { selected = e; } });
  show(root, "Registru jurnal",
    periodOf(root, (v) => screens.journal(root, v), pick("Tipul", "kind", "Toate tipurile", kinds.map((k) => [k, k]), o.kind), activities.length && activityPick(activities, o.activity), projects.length && projectPick(),
      check("Cumulare pe document + conturi", "by_document", o.by_document), check("Inclusiv operații cu conturi din afara bilanțului", "off_balance", o.off_balance),
      button("_Tipărire", printJournal), quickSearch(() => table)),
    el("div", { class: "bar" },
      button("Fișă debit", () => card("debit")),
      button("Fișă credit", () => card("credit")),
      button("Tipărire cumulată pe sintetice", () => centralise("Centralizator pe conturi sintetice", (e) => `${e.debit}|${e.credit}`,
        [text("Cont debit", "debit"), text("Cont credit", "credit")], flat)),
      button("Tipărire cumulată pe sintetice și date", () => centralise("Centralizator pe conturi sintetice și date", (e) => `${e.date}|${e.debit}|${e.credit}`,
        [date("Data", "date"), text("Cont debit", "debit"), text("Cont credit", "credit")], dated)),
      button("Totaluri pe luni și zile", () => {
        const days = totalled(entries, (e) => e.date);
        const months = totalled(days, (e) => e.date.slice(0, 7));
        const lines = months.flatMap((m) => [...days.filter((d) => d.date.startsWith(m.date.slice(0, 7))).map((d) => [roDate(d.date), d.amount]),
          [`Total ${monthTitle(m.date.slice(0, 7))}`, m.amount]]);
        note.replaceChildren(el("h2", {}, "Totaluri pe luni și zile"), grid([{ title: "Perioada", show: (l) => l[0] }, amount("Suma", (l) => l[1])], lines),
          el("div", { class: "bar" }, button("Tipărire totaluri", () => print())));
      })),
    note, table);
}

export const accountReports = { balance, sheet, ledger, journal };
