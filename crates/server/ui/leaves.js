// `Concedii`: one window for the medical certificates and for the other leaves of an employee,
// and the printed lists of the certificates of a payroll.
import { preview, sheet } from "./staff.js";
import { amount, app, ask, book, button, cents, check, choice, date, digitsOnly, el, field, grid, guarded, iso, money, monthTitle, open, query, roDate, say, short, show, text, today, typed, values, newDate, must } from "./ui.js";

const salaried = new Set(["permanent", "collaborator", "administrator", "assimilated"]);
const leaveKinds = [["annual", "Concediu de odihnă"], ["unpaid", "Concediu fără plată"], ["parental", "Concediu pentru părinți"], ["child_care", "Concediu creștere copil"],
  ["reduced_50", "Reducere timp de lucru 50%"], ["reduced_80", "Reducere timp de lucru 80%"], ["technical", "Șomaj tehnic"], ["technical_oug30", "Șomaj tehnic OUG30"], ["suspension", "Suspendare"]];
const places = [["1", "Medic de familie"], ["2", "Spital"], ["3", "Ambulatoriu"], ["4", "CAS"], ["5", "CEX"]];
const payers = [["", "după cod"], ["FS", "FS"], ["CCI", "CCI"], ["FAAMBP", "FAAMBP"]];
const labelOf = (list, key) => list.find(([k]) => k === key)?.[1] ?? "";

const day = (label, name, value, props) => field(label, name, value ?? "", { type: "date", ...props });
const whole = (label, name, value, props) => field(label, name, value ?? "", { inputmode: "numeric", oninput: digitsOnly, ...props });
const lei = (label, name, value, props) => field(label, name, value === null || value === undefined ? "" : short(value), { inputmode: "decimal", ...props });
const numberOr = (value) => (value ? Number(value) : null);
const two = (value) => (value / 100).toFixed(2);

/** Opens the window for an employee, on the certificates as the reference program does. */
export async function openLeaves(employee, tab = "sick") {
  app.leaves = { employee, tab, id: null };
  await open("leaves");
}

/** Open payrolls take a change at once, so none is validated with old figures. */
async function saved() {
  let refused = null;
  // Who has no right to the payrolls leaves them to those who have.
  for (const p of await book("GET", "/payrolls").catch(() => [])) {
    if (!p.validated) await book("POST", `/payrolls/${p.id}/refresh`, {}).catch((error) => { refused ??= error; });
  }
  await open("leaves");
  if (refused) say(`Concediul a fost salvat. Statul de salarii nu s-a putut calcula: ${refused.message}`, true); else say("Salvat");
}

/** The record buttons of a page, and its form over the table. */
function records({ path, blank, fields, read, current, who }) {
  const holder = el("div");
  const edit = async (record, isNew) => {
    // The row does not name the person, who is chosen above the tabs.
    const whose = el("p", { class: "wide whose" }, isNew ? "Concediu nou pentru: " : "Modificați concediul pentru: ", el("strong", {}, `${who.code} ${who.name}`));
    const form = el("form", { class: "form" }, whose, ...(await fields(record)));
    form.append(el("div", { class: "bar" }, button("_Salvez", async () => {
      const kept = await book(isNew ? "POST" : "PUT", isNew ? path : `${path}/${record.id}`, read(values(form), record));
      app.leaves.id = kept.id;
      await saved();
    }, { class: "main" }), button("_Renunț", () => holder.replaceChildren())));
    holder.replaceChildren(form);
    form.querySelector("input, select").focus();
  };
  const chosen = (work) => () => (current() ? work(current()) : say("Selectați o linie", true));
  return { holder, chosen, buttons: [
    button("_Adaug", () => edit(blank(), true)),
    button("_Modific", chosen((r) => edit(r, false))),
    button("_Șterg", chosen(async (r) => {
      if (!(await ask("Ștergeți linia selectată?"))) return;
      await book("DELETE", `${path}/${r.id}`);
      app.leaves.id = null;
      await saved();
    })),
  ] };
}

// ---------------------------------------------------------------- Concedii medicale

const baseHeads = ["Luna", "An", "Zile lucrătoare", "Zile lucrate", "Zile CM", "Total salariu", "Indemnizații CM", "Venit brut", "Venit luat în bază"];
const totalOf = (months, key) => two(months.reduce((s, m) => s + cents(m[key]), 0));
const countOf = (months, key) => months.reduce((s, m) => s + m[key], 0);
/** The daily average with four decimals, as the reference program prints it. */
const average = (base) => (base.days ? (cents(base.income) / 100 / base.days).toFixed(4) : "0.0000");
const missing = "Lunile fără stat validat nu au sume. Completați Zile bază și Venituri bază calcul pe certificat, în rând, la dreapta (Tab sau bara de jos).";

/** The six months on the screen, and what they give together. */
function baseSide(base) {
  const known = (key) => (m) => (m.known ? money(m[key]) : "");
  const count = (title, key) => ({ title, num: true, show: (m) => (m.known ? m[key] : "") });
  const box = (label, value) => el("label", {}, label, el("input", { value, readonly: true, size: 11, class: "num" }));
  return [
    el("strong", {}, "Baza de calcul din state: cele 6 luni dinaintea concediului"),
    grid([{ title: "Luna", num: true, show: (m) => Number(m.month.slice(5)) }, { title: "An", show: (m) => m.month.slice(0, 4) }, { title: "Zile lucrătoare", num: true, show: (m) => m.working },
      count("Zile stagiu", "worked"), count("Zile CM", "sick_days"), ...[["Total salariu", "salary"], ["Indemnizații CM", "sick_pay"], ["Venit brut", "income"]].map(([title, key]) => ({ title, num: true, show: known(key) }))],
    base.months, { aside: true }),
    el("strong", {}, "Pe certificatul ales"),
    el("div", { class: "base-sums" }, box("Zile bază de calcul (+zile CM):", base.days), box("Venituri bază de calcul:", money(base.income)), box("Media zilnică (bază calcul):", average(base)),
      el("p", { class: "note" }, base.typed ? "Zilele și veniturile sunt cele scrise pe certificat."
        : base.complete ? "Din state. Pentru alte valori, completați pe certificat Zile bază și Venituri bază calcul." : missing)),
  ];
}
const monthsOnly = (months) => {
  const complete = months.every((m) => m.known) && countOf(months, "days") > 0;
  return { months, complete, typed: false, days: countOf(months, "days"), income: totalOf(months, "counted") };
};

/** `Calcul indemnizație concediu medical` on paper. */
async function printBase(root, leave, who) {
  const base = await book("GET", `/sick-leaves/${leave.id}/base`);
  const { months } = base;
  const last = months.at(-1).month;
  const end = new Date(Number(last.slice(0, 4)), Number(last.slice(5)), 0);
  // The column of the limit of twelve minimum wages is there when a month went over it.
  const capped = months.some((m) => m.counted !== m.income);
  const cut = (cells) => (capped ? cells : cells.slice(0, -1));
  const amounts = ["salary", "sick_pay", "income", "counted"];
  await preview(root, "Calcul indemnizație concediu medical", { month: leave.from.slice(0, 7) }, () => [
    el("p", {}, `${roDate(`${months[0].month}-01`)} - ${roDate(iso(end))}`), el("p", {}, el("strong", {}, who.name)),
    el("p", {}, `Certificat ${leave.series} ${leave.number}, cod ${leave.code}, ${roDate(leave.from)} - ${roDate(leave.to)}`),
    sheet(cut(baseHeads), [...months.map((m) => cut([Number(m.month.slice(5)), m.month.slice(0, 4), m.working, ...(m.known ? [m.worked, m.sick_days, ...amounts.map((key) => money(m[key]))] : ["", "", "", "", "", ""])])),
      cut(["", "", "Total", countOf(months, "worked"), countOf(months, "sick_days"), ...amounts.map((key) => money(totalOf(months, key)))])]),
    el("div", { class: "base-end" }, el("p", {}, `Total zile calculate (+zile CM): ${base.days}${base.typed ? " (scrise pe certificat)" : ""}`), el("p", {}, `Total sume calculate: ${money(base.income)}`),
      el("p", {}, el("strong", {}, `Indemnizația zilnică (bază calcul): ${average(base)}`)),
      base.percent && !["10", "11"].includes(leave.code) ? el("p", {}, `Procent acordat: ${base.percent}%. Pe zi: ${perDay(base.daily, base.percent)}`) : null,
      base.complete ? null : el("p", { class: "bad" }, `Calcul incomplet. ${missing}`)),
  ], { back: () => open("leaves") });
}

/** The allowance of one day: exact, without the zeros at the end. */
const perDay = (daily, percent) => (cents(daily) * percent / 10000).toFixed(4).replace(/(\.\d\d)(\d*?)0+$/, "$1$2");

async function sickPage(root, who) {
  const state = app.leaves;
  const codes = await book("GET", `/sick-codes${query({ date: iso(today) })}`);
  // The figures are pay. Who has no right to it gets the certificates alone.
  const found = await book("GET", `/sick-table${query({ employee: who.id })}`).catch(async () => (await book("GET", "/sick-leaves")).filter((s) => s.employee === who.id).map((leave) => ({ leave, days: "", figures: null, locked: false })));
  const rows = found.map(({ leave, ...rest }) => ({ ...rest, ...leave }));
  let current = rows.find((r) => r.id === state.id) ?? rows.at(-1) ?? null;
  const below = el("div", { class: "under sick-base" });
  const typeOf = (code) => codes.find((c) => c.code === code)?.name ?? "";
  const drawBase = async () => {
    if (!current) return below.replaceChildren(...baseSide(monthsOnly([])));
    const base = await book("GET", `/sick-leaves/${current.id}/base`).catch(() => null);
    below.replaceChildren(...(base ? baseSide(base) : []));
  };
  const figure = (title, read) => ({ title, num: true, show: (r) => (r.figures ? read(r.figures) : "") });
  const typedOr = (title, key, shown) => ({ title, num: true, show: (r) => (r.figures ? shown(r.figures[key]) : r[key] === null ? "" : shown(r[key])) });
  const columns = [text("Serie", "series"), text("Număr", "number"), text("Serie CM inițial", "initial_series"), text("Număr CM inițial", "initial_number"),
    { title: "Data acordării", key: "granted", show: (r) => (r.granted ? roDate(r.granted) : ""), sort: (r) => r.granted }, { title: "Tip concediu", key: "type", show: (r) => typeOf(r.code) }, text("Cod", "code"),
    text("Cod diagnostic", "diagnosis"), text("Cod urgență", "emergency_code"), text("Cod boală contagioasă", "contagious_code"), { title: "Locul de prescriere", key: "place", show: (r) => labelOf(places, String(r.place)) },
    date("De la", "from"), date("Până la", "to"), { title: "Nr. zile CM", num: true, show: (r) => r.days }, { title: "Suportat din", key: "payer", show: (r) => (r.payer || labelOf(payers, "")) },
    typedOr("Zile bază", "base_days", (v) => v), { title: "Prima zi neplătită", box: true, show: (r) => (r.figures && r.days > r.figures.days_employer + r.figures.days_fund ? el("span", { class: "tick" }, "da") : "") },
    typedOr("Venituri bază calcul", "base_income", money), figure("Media zilnică (bază calcul)", (f) => money(f.daily)), typedOr("Procent acordat", "percent", (v) => v),
    { title: "Indemnizație zilnică", num: true, show: (r) => (r.figures && !["10", "11"].includes(r.code) ? perDay(r.figures.daily, r.figures.percent) : "") },
    figure("Suma angajator", (f) => money(f.employer)), figure("Suma FNUASS", (f) => money(f.fund)),
    figure("Diferența FS din luna precedentă", (f) => money(f.difference_employer)), figure("Diferența CCI din luna precedentă", (f) => money(f.difference_fund)), text("CNP copil sau pacient", "child_cnp"), text("Medic", "doctor")];

  const page = records({
    path: "/sick-leaves", current: () => current, who,
    blank: () => ({ series: "", number: "", initial_series: "", initial_number: "", initial_from: null, granted: null, code: "01", diagnosis: "", emergency_code: "", contagious_code: "", place: 1,
      from: null, to: null, percent: null, base_days: null, base_income: null, expert_note: "", child_cnp: "", doctor: "", national_programme: false, payer: "", new_salary: null }),
    fields: (r) => {
      // A new certificate has no months under it until its first day is typed.
      if (!r.id) below.replaceChildren(...baseSide(monthsOnly([])));
      const type = choice("Tip concediu", "type", codes.map((c) => [c.code, c.name]), r.code);
      const code = whole("Cod", "code", r.code, { maxlength: 2 });
      const percent = whole("Procent acordat", "percent", r.percent, { maxlength: 3 });
      const paid = choice("Suportat din", "payer", payers, r.payer);
      const payer = paid.querySelector("select");
      payer.title = "FAAMBP numai după avizul casei de pensii sau al direcției de sănătate publică. Primele 3 zile le suportă firma";
      payer.addEventListener("change", () => hint());
      const [list, typedCode, share] = [type.querySelector("select"), code.querySelector("input"), percent.querySelector("input")];
      typedCode.title = "Se completează din Tip concediu. Dacă scrieți codul, se alege tipul lui";
      const hint = () => {
        const rule = codes.find((c) => c.code === typedCode.value)?.percent ?? "";
        // A work accident or an occupational disease that was confirmed: Law 346/2002, art. 33.
        const confirmed = payer.value === "FAAMBP" && ["02", "03", "04"].includes(typedCode.value);
        share.placeholder = confirmed ? "80" : { R: "", T: "" }[rule] ?? rule;
      };
      list.addEventListener("change", () => { typedCode.value = list.value; hint(); });
      typedCode.addEventListener("change", () => {
        if (codes.some((c) => c.code === typedCode.value)) list.value = typedCode.value;
        else { say(`Codul ${typedCode.value} nu este în listă`, true); typedCode.value = list.value; }
        list.dispatchEvent(new Event("change", { bubbles: true }));
      });
      hint();
      // Some codes ask for more, and the two bases of a certificate come together.
      typedCode.addEventListener("change", () => queueMicrotask(() => needs(typedCode.form)));
      const needs = (form) => {
        if (!form) return;
        const v = values(form);
        const wanted = { emergency_code: v.code === "06", contagious_code: ["05", "51"].includes(v.code), child_cnp: ["09", "91", "92", "17"].includes(v.code),
          new_salary: v.code === "11", base_days: Boolean(v.base_income), base_income: Boolean(v.base_days) };
        for (const [name, on] of Object.entries(wanted)) form.querySelector(`[name=${name}]`).required = on;
      };
      list.addEventListener("change", () => queueMicrotask(() => needs(list.form)));
      const from = day("De la", "from", r.from, { required: true });
      // The months come up once the first day is typed. They hold pay: not everybody gets them.
      from.addEventListener("change", guarded(async (e) => {
        if (!e.target.value) return;
        const months = await book("GET", `/sick-base${query({ employee: who.id, from: e.target.value })}`).catch(() => null);
        if (months) below.replaceChildren(...baseSide(monthsOnly(months)));
      }));
      return [field("Serie", "series", r.series, { required: true }), field("Număr", "number", r.number, { required: true }), field("Serie CM inițial", "initial_series", r.initial_series), field("Număr CM inițial", "initial_number", r.initial_number),
        day("Data acordării", "granted", r.granted), type, code, field("Cod diagnostic", "diagnosis", r.diagnosis, { required: true }), field("Cod urgență", "emergency_code", r.emergency_code),
        field("Cod boală contagioasă", "contagious_code", r.contagious_code), choice("Locul de prescriere", "place", places, String(r.place)), from, day("Până la", "to", r.to, { required: true }),
        paid, whole("Zile bază", "base_days", r.base_days, { placeholder: "din state" }), lei("Venituri bază calcul", "base_income", r.base_income, { placeholder: "din state" }), percent,
        field("CNP copil sau pacient", "child_cnp", r.child_cnp), field("Medic", "doctor", r.doctor, { placeholder: "nume, nr. convenție" }), field("Nr. aviz medic expert", "expert_note", r.expert_note),
        day("Prima zi a certificatului inițial (dacă l-a plătit alt angajator)", "initial_from", r.initial === null ? r.initial_from : null),
        lei("Venit lunar la noul loc sau cu timp redus (codurile 10 și 11)", "new_salary", r.new_salary), check("Program național de sănătate", "national_programme", r.national_programme)];
    },
    read: (v) => ({ ...v, employee: who.id, initial: null, initial_from: v.initial_from || null, place: Number(v.place), granted: v.granted || v.from || null, from: v.from || null, to: v.to || null,
      percent: numberOr(v.percent), base_days: numberOr(v.base_days), base_income: v.base_income ? typed(v.base_income) : null, new_salary: v.new_salary ? typed(v.new_salary) : null }),
  });
  /** A list of the payroll of the month in which the chosen certificate is. */
  const ofMonth = (work) => async () => {
    const month = current?.from.slice(0, 7) ?? app.payrollMonth;
    const payroll = month && (await book("GET", "/payrolls")).find((p) => p.month === month);
    if (!payroll) return say(month ? `Luna ${monthTitle(month)} nu are stat de salarii` : "Selectați o linie", true);
    await work(payroll);
  };
  const back = () => open("leaves");
  await drawBase();
  // Given up, the months are again those of the chosen certificate.
  new MutationObserver(() => { if (!page.holder.childElementCount) drawBase(); }).observe(page.holder, { childList: true });
  return {
    buttons: [...page.buttons, button("Calcul _bază...", page.chosen((r) => printBase(root, r, who)), { title: "Arată calculul pentru certificatul ales, de tipărit. Nu scrie în Zile bază și Venituri bază calcul" }), button("_Lista CM...", ofMonth((p) => sickList(root, p, back))),
      button("Centralizator _CM...", ofMonth((p) => sickSummary(root, p, true, back))), button("Centralizator _integral...", ofMonth((p) => sickSummary(root, p, false, back)))],
    parts: [page.holder, grid(columns, rows, { selected: (r) => r.id === current?.id, onselect: guarded(async (r) => { current = r; state.id = r.id; await drawBase(); }) }), below],
  };
}

// ---------------------------------------------------------------- Lists of a payroll

const sickHeads = ["Salariat", "Serie și număr", "Cod", "De la", "Până la", "%", "Zile", "Angajator", "FNUASS", "Zile bază", "Venit bază", "Media zilnică", "Suma angajator", "Suma FNUASS", "Diagnostic", "Medic"];
const together = (r, key, extra) => two(cents(r[key]) + cents(r[extra]));
const sickRow = (s) => [s.name, `${s.series} ${s.number}`, s.code, roDate(s.from), roDate(s.to), s.percent, s.days, s.days_employer, s.days_fund, s.base_days, money(s.base_income), money(s.daily),
  money(together(s, "employer", "difference_employer")), money(together(s, "fund", "difference_fund")), s.diagnosis, s.doctor];
const toPayroll = () => open("payroll");

export async function sickList(root, p, back = toPayroll) {
  const rows = await book("GET", `/payrolls/${p.id}/sick`);
  if (!rows.length) return say("Statul nu are concedii medicale", true);
  const { people } = await book("GET", `/payrolls/${p.id}`);
  const who = (s) => people.find((x) => x.employee === s.employee);
  await preview(root, "Lista concediilor medicale", p, () => [el("p", {}, `Casa de Asigurări de Sănătate: ${app.firm.county}`),
    sheet([...sickHeads, "CNP", "Funcția"], rows.map((s) => [...sickRow(s), who(s)?.cnp ?? "", who(s)?.job ?? ""]))], { back });
}

/** By code: the leaves of the health fund only, or all of them. A grid, so it exports to Excel. */
export async function sickSummary(root, p, fundOnly, back = toPayroll) {
  const all = await book("GET", `/payrolls/${p.id}/sick`);
  const found = fundOnly ? all.filter((r) => cents(r.fund) + cents(r.difference_fund)) : all;
  if (!found.length) return say(fundOnly ? "Luna nu are concedii suportate din CCI" : "Statul nu are concedii medicale", true);
  const by = [...new Set(found.map((r) => r.code))].sort().map((code) => {
    const mine = found.filter((r) => r.code === code);
    const lei_ = (key, extra) => two(mine.reduce((s, r) => s + cents(r[key]) + cents(r[extra]), 0));
    return { code, certificates: mine.length, days: countOf(mine, "days"), days_employer: countOf(mine, "days_employer"), days_fund: countOf(mine, "days_fund"), employer: lei_("employer", "difference_employer"), fund: lei_("fund", "difference_fund") };
  });
  const number = (title, key) => ({ title, num: true, show: (r) => r[key] });
  const sum = (title, key) => amount(title, (r) => r[key], () => totalOf(by, key));
  // Every certificate with what a request to the health insurance house names, after the sums by code.
  const [{ people }, typedIn] = await Promise.all([book("GET", `/payrolls/${p.id}`), book("GET", "/sick-leaves")]);
  const certificate = (r) => typedIn.find((s) => s.employee === r.employee && s.series === r.series && s.number === r.number);
  await preview(root, fundOnly ? "Centralizator concedii medicale" : "Centralizator integral concedii medicale", p,
    () => [grid([text("Cod", "code"), number("Certificate", "certificates"), number("Zile", "days"), number("Zile angajator", "days_employer"), number("Zile FNUASS", "days_fund"), sum("Angajator", "employer"), sum("FNUASS", "fund")], by, { total: by }),
      sheet(["Nr. crt.", "Asigurat", "CNP asigurat", "CNP copil", "Serie și număr", "Certificat inițial", "Cod", "Diagnostic"],
        found.map((r, i) => [i + 1, r.name, people.find((x) => x.employee === r.employee)?.cnp ?? "", certificate(r)?.child_cnp ?? "", `${r.series} ${r.number}`,
          `${certificate(r)?.initial_series ?? ""} ${certificate(r)?.initial_number ?? ""}`.trim(), r.code, r.diagnosis]))], { back });
}

// ---------------------------------------------------------------- Concedii de odihnă și altele

/** A request or a decision of one leave, ready to edit and print. */
async function leaveDocument(slot, leave) {
  const made = await book("GET", `/leaves/${leave.id}/document${query({ date: iso(today) })}`);
  const body = el("textarea", { rows: 18, cols: 100, "aria-label": "Textul documentului", class: "wide" });
  const printed = el("pre", { class: "printout document" });
  body.value = printed.textContent = made.body;
  body.addEventListener("input", () => { printed.textContent = body.value; });
  const declared = leave.kind === "parental" ? button("Declarația pe propria răspundere", async () => {
    const other = await book("GET", `/leaves/${leave.id}/declaration${query({ date: iso(today) })}`);
    body.value = printed.textContent = other.body;
    slot.querySelector("h2").textContent = other.title;
  }) : null;
  slot.replaceChildren(el("h2", {}, made.title), el("div", { class: "bar" }, button("Tipărire", () => print()), declared, button("Închid documentul", () => slot.replaceChildren())), body, printed);
}

/** `Programare concedii de odihnă`: every employee with the periods of annual leave in the interval. */
function schedule(paper) {
  const year = (app.payrollMonth ?? newDate()).slice(0, 4);
  const from = day("Din data", "from", `${year}-01-01`), to = day("Până în data", "to", `${year}-12-31`);
  const out = el("div", { class: "printout" });
  const draw = guarded(async () => {
    const period = { from: values(from).from, to: values(to).to };
    const [status, leaves, lengths] = await Promise.all([book("GET", `/leave-status${query({ year: period.from.slice(0, 4) })}`), book("GET", "/leaves"), book("GET", "/leave-days")]);
    const lines = status.map((s, i) => {
      const mine = leaves.filter((l) => l.employee === s.employee && l.kind === "annual" && l.from <= period.to && l.to >= period.from);
      return [i + 1, s.name, s.yearly, mine.map((l) => `${roDate(l.from)} - ${roDate(l.to)}`).join("; "), mine.reduce((sum, l) => sum + (lengths.find((d) => d.id === l.id)?.days ?? 0), 0), ""];
    });
    out.replaceChildren(el("p", {}, app.firm.name), el("h2", {}, `Programare concedii de odihnă, ${roDate(period.from)} - ${roDate(period.to)}`),
      sheet(["Nr. crt.", "Salariat", "Zile CO pe an", "Perioade de concediu", "Zile", "Semnătura"], lines), el("p", { class: "signatures" }, `Data: ${roDate(iso(today))}        Director: ____________`));
  });
  for (const node of [from, to]) node.addEventListener("change", draw);
  paper.replaceChildren(el("div", { class: "bar" }, from, to, button("Tipărire", () => print()), button("Închid documentul", () => paper.replaceChildren())), out);
  draw();
}

async function otherPage(root, who) {
  const state = app.leaves;
  const [all, counted] = await Promise.all([book("GET", "/leaves"), book("GET", "/leave-days")]);
  const rows = all.filter((l) => l.employee === who.id);
  let current = rows.find((r) => r.id === state.id) ?? rows.at(-1) ?? null;
  const paper = el("div", { class: "holder" });
  const page = records({
    path: "/leaves", current: () => current, who,
    blank: () => ({ kind: "annual", from: "", to: "", note: "" }),
    fields: (r) => [choice("Tip concediu", "kind", leaveKinds, r.kind), day("De la", "from", r.from, { required: true }), day("Până la", "to", r.to, { required: true }), field("Explicație", "note", r.note)],
    read: (v) => ({ ...v, employee: who.id }),
  });
  return {
    buttons: [...page.buttons, button("_Programare concedii odihnă...", () => schedule(paper)), button("_Cerere / decizie...", page.chosen((r) => leaveDocument(paper, r)))],
    parts: [page.holder, grid([{ title: "Tip concediu", key: "kind", show: (r) => labelOf(leaveKinds, r.kind) }, date("De la", "from"), date("Până la", "to"),
      { title: "Nr. zile lucrătoare", num: true, show: (r) => counted.find((d) => d.id === r.id)?.days ?? 0 }, text("Explicație", "note")], rows,
    { selected: (r) => r.id === current?.id, onselect: (r) => { current = r; state.id = r.id; } }), paper],
  };
}

const pages = [["sick", "Concedii medicale", sickPage], ["other", "Concedii de odihnă / Concedii fără plată / Suspendări", otherPage]];

async function leaves(root) {
  const people = (await book("GET", "/employee-names")).filter((e) => salaried.has(e.contract));
  const state = app.leaves ??= { employee: null, tab: "sick", id: null };
  const who = people.find((e) => e.id === state.employee) ?? people[0];
  if (!who) return show(root, "Concedii", el("p", { class: "note" }, "Nu există salariați."));
  state.employee = who.id;
  const to = async (changed) => { Object.assign(state, { id: null }, changed); await open("leaves"); };
  const person = choice("Salariat", "employee", people.map((e) => [String(e.id), `${e.code} ${e.name}`]), String(who.id));
  person.classList.add("leave-person");
  person.addEventListener("change", guarded((e) => to({ employee: Number(e.target.value) })));
  const [, , draw] = pages.find(([key]) => key === state.tab);
  root.layout = state.tab === "sick" ? "leaves" : "otherLeaves";
  // The files belong to the certificate or to the leave, not to the employee.
  root.files = state.tab === "sick" ? "sick" : "leave";
  const { buttons, parts } = await draw(root, who);
  show(root, "Concedii", el("div", { class: "bar stay" }, person), el("div", { class: "bar" }, ...pages.map(([key, label]) => button(label, () => to({ tab: key }), { "aria-pressed": String(key === state.tab) }))),
    el("div", { class: "bar" }, ...buttons), ...parts);
}

export const leaveScreens = { leaves };
