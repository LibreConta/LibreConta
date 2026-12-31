// Payroll: the settings, the employees and the payroll of each month.
import { pin } from "./widths.js";
import { lockColumn } from "./icons.js";
import { cardWindow, employeeFileButtons, occupationSearch, otherContracts, payrollTabs, personRegister } from "./people.js";
import { bonusKinds, bonusWindow, hourKinds, hoursFields, rightKinds, rightsFields } from "./pay-kinds.js";
import { addressHelpers, calendar, journalTemplate, mailButton, paymentFields, preview, setupExtras, setupWindow, sheet, sickPercents, statement, summaryWindow, ticketsWindow, wageOf } from "./staff.js";
import { fieldsForm } from "./files.js";
import { openLeaves, sickList, sickSummary } from "./leaves.js";
import { simulationWindow } from "./simulation.js";
import { timesheetScreen } from "./timesheet.js";
import { d112Screen } from "./d112-screen.js";
import { download as saveDrafts } from "./tax.js";
import { coinsuredForm, conditionFields, detachedFields, motiveFields } from "./d112.js";
import { amount, app, ask, book, button, cents, check, choice, date, detailsButton, digitsOnly, el, entryGrid, field, flag, grid, guarded, iso, leave, money, monthNames, monthTitle, nextCode, open, query, quickSearch, roDate, say, short, show, sided, text, today, typed, values, withHeaders, newLine, newDate, must, wrong } from "./ui.js";

const contracts = [["permanent", "Permanent"], ["collaborator", "Colaborator"], ["administrator", "Contract de administrare"], ["assimilated", "Alte categorii asimilate salariilor"], ...otherContracts];
const salaryKinds = [["monthly", "Lunar"], ["hourly", "Orar"], ["plan", "Plan"]];
/** `CAS individuală`: the working conditions, or no CAS at all. */
const casKinds = [["normal", "Normală"], ["hard", "Deosebită"], ["special", "Specială"], ["none", "Fără"]];
const casKind = (e) => (e.cas_due ? e.conditions ?? "normal" : "none");
const bases = [["salary", "Salariu bază"], ["bonuses", "Salariu bază + sporuri perm."], ["worked", "Salariu af. timp lucrat"], ["gross", "Venit brut realizat"], ["net", "Salariu net"]];
const sources = [["taxable", "Venit bază calcul"], ["worked", "Salariu aferent timpului lucrat"], ["gross", "Total salariu"], ["net", "Salariu net"], ["base_only", "Doar din baza impozabilă"], ["none", "Nu se reține"]];
const labelOf = (list, key) => list.find(([k]) => k === key)?.[1] ?? "";

/** Fields named as the values of a record. */
const texts = (list, record) => list.map(([key, label, props]) => field(label, key, record[key] ?? "", props));
const day = (label, name, value) => field(label, name, value ?? "", { type: "date" });
const sum = (title, key, rows) => amount(title, (r) => r[key], rows && (() => (rows.reduce((s, r) => s + cents(r[key]), 0) / 100).toFixed(2)));
const count = (title, key) => ({ title, num: true, show: (r) => r[key] || "", sort: (r) => r[key] });
const whole = (value) => short(typed(value));

const cancel = (slot) => button("_Renunț", () => slot.replaceChildren());
const save = (work) => button("_Salvez", work, { class: "main" });

/** A list with add, change and delete. `fields` makes the inputs, `read` the body to send. */
function records(slot, { title, path, rows, columns, blank, fields, read, key = (r) => r.id, reload, tools = [] }) {
  let selected = null;
  const holder = el("div");
  const edit = (record, isNew) => {
    const form = el("form", { class: "form" });
    form.append(...fields(record), el("div", { class: "bar" }, save(async () => {
      await book(isNew ? "POST" : "PUT", isNew ? path : `${path}/${key(record)}`, read(values(form), record));
      await reload();
      say("Salvat");
    }), cancel(holder)));
    holder.replaceChildren(form);
    form.querySelector("input, select").focus();
  };
  const chosen = (work) => () => (selected ? work(selected) : say("Selectați o linie", true));
  slot.replaceChildren(el("h2", {}, title),
    el("div", { class: "bar" },
      button("Adaug", () => edit(blank(), true)),
      button("Modific", chosen((r) => edit(r, false))),
      button("Șterg", chosen(async (r) => {
        if (!(await ask("Ștergeți linia selectată?"))) return;
        await book("DELETE", `${path}/${key(r)}`);
        await reload();
      })),
      ...tools.map(([label, work]) => button(label, () => work(selected)))),
    holder, grid(columns, rows, { remember: (r) => { selected = r; } }));
}

const plain = (value) => (cents(value) ? money(value) : "");

const sumOf = (list, key) => money2(list.reduce((s, r) => s + cents(r[key]), 0));
const given = (rows) => rows.filter(([, v]) => v !== "" && v !== 0 && v !== "0.00" && v !== undefined);
/** Labels and their values, `across` pairs to a line. What is empty takes no place. */
function facts(list, across) {
  const shown = given(list);
  const rows = Array.from({ length: Math.ceil(shown.length / across) }, (_, i) => shown.slice(i * across, (i + 1) * across).flat());
  return el("table", { class: "facts" }, el("tbody", {}, ...rows.map((cells) => el("tr", {}, ...cells.map((c, i) => el(i % 2 ? "td" : "th", {}, String(c)))))));
}
/** Amounts by name, in the order of the names. */
function byName(rows, amount) {
  const sums = new Map();
  for (const r of rows) sums.set(r.name, (sums.get(r.name) ?? 0) + cents(amount(r)));
  return [...sums].sort(([a], [b]) => a.localeCompare(b, "ro")).map(([name, value]) => [name, plain(money2(value))]);
}
const dayCount = (line, hours) => (line.norm ? Math.round((hours / line.norm) * 10) / 10 : "");

/** What one line of the payroll holds, for the statement of pay and for the payslip. */
function lineFacts(p, l, { names, parts, withheld }) {
  const mine = (list) => list.filter((r) => r.employee === l.employee);
  const hours = (p.hours * l.norm) / 8;
  return [["Salariu de încadrare", money(l.salary)], ["Salariu orar", hours ? money2(Math.round(cents(l.salary) / hours)) : ""], ["Norma (ore pe zi)", l.norm],
    ["Zile lucrate", dayCount(l, l.hours)], ["Ore lucrate", l.hours], ["Concediu fără plată (ore)", l.input.unpaid_hours], ["Absențe (ore)", l.input.absence_hours],
    ["Ore suplimentare", l.input.overtime_1 + l.input.overtime_2], ["Plata orelor suplimentare", plain(money2(cents(l.hour_pay[0]) + cents(l.hour_pay[1])))],
    ["Ore de noapte", l.input.night_hours], ["Spor de noapte", plain(l.hour_pay[2])], ["Salariu pentru timpul lucrat", plain(l.salary_worked)],
    ...byName(mine(parts).filter((part) => part.kind !== "redirect"), (part) => part.amount), ...given(names.map((name, i) => [name, plain(l.input.items[i])])),
    ["Concediu de odihnă (ore)", l.leave_hours], ["Concediu de odihnă", plain(l.leave_pay)], ["Concediu medical (ore)", l.sick_hours],
    ["Concediu medical (angajator)", plain(l.sick_employer)], ["Concediu medical (FNUASS)", plain(l.sick_fund)], ["Șomaj tehnic", plain(l.technical_pay)],
    ["Salarii compensatorii", plain(l.severance)], ["Rețineri din salariul brut", plain(l.retained_gross)], ["Venit brut realizat", money(l.earned)],
    ["din care tichete", plain(l.input.vouchers)], ["din care avantaje în natură", plain(l.benefit)], ["CAS", money(l.cas)], ["CASS", money(l.cass)],
    ["Sumă netaxabilă din salariul minim", plain(l.tax_free)], ["Deducere personală", plain(l.deduction)], ["Bază impozit", money(l.base)], ["Impozit", money(l.tax)],
    ["Salariu net", money(l.salary_net)], ["Avans", plain(l.advance)], ...byName(mine(withheld), (w) => w.from_pay).map(([name, value]) => [`Reținere: ${name}`, value]),
    ["Total rețineri", plain(l.retained)], ["Rest de plată", money(l.rest)]];
}

/** Who the line is for, as the statement of pay names them. */
function personLine(l, people) {
  const who = people.find((x) => x.employee === l.employee);
  if (!who) return "";
  const contract = `Contract nr. ${who.contract_number}${who.contract_date ? ` din ${roDate(who.contract_date)}` : ""}`;
  return [who.cnp && `CNP ${who.cnp}`, contract, who.job].filter(Boolean).join(" · ");
}
const signature = () => el("p", {}, "Semnătura: ____________________");

/** `Recapitulație`: every kind of pay and of what is held, over all the lines. */
function summary(p, lines, { names, parts, withheld }) {
  const ids = new Set(lines.map((l) => l.employee));
  const kept = (list) => list.filter((r) => ids.has(r.employee));
  const sum = (key) => plain(sumOf(lines, key));
  const typedIn = (key) => lines.reduce((s, l) => s + l.input[key], 0);
  const hourPay = (i) => plain(money2(lines.reduce((s, l) => s + cents(l.hour_pay[i]), 0)));
  const rows = [["Salariați", lines.length], ["Salarii de încadrare", sum("salary")], ["Salarii pentru timpul lucrat", sum("salary_worked")],
    ["Sporuri permanente", sum("permanent")], ...byName(kept(parts).filter((part) => part.kind === "bonus"), (part) => part.amount).map(([n, v]) => [`din care ${n}`, v]),
    ["Ore suplimentare 1", hourPay(0)], ["Ore suplimentare 2", hourPay(1)], ["Ore de noapte", hourPay(2)],
    ...byName(kept(parts).filter((part) => ["hour", "parental"].includes(part.kind)), (part) => part.amount),
    ...names.map((name, i) => [name, plain(money2(lines.reduce((s, l) => s + cents(l.input.items[i]), 0)))]),
    ["Concedii de odihnă", sum("leave_pay")], ["Șomaj tehnic", sum("technical_pay")], ["Concedii medicale angajator", sum("sick_employer")],
    ["Concedii medicale FNUASS", sum("sick_fund")], ["Salarii compensatorii", sum("severance")], ["Ore absențe", typedIn("absence_hours")],
    ["Avantaje în natură", sum("benefit")], ["Tichete", plain(money2(lines.reduce((s, l) => s + cents(l.input.vouchers), 0)))],
    ["Rețineri din salariul brut", sum("retained_gross")], ["Venit brut realizat", sum("earned")], ["CAS", sum("cas")], ["Diferență CAS", plain(p.cas_difference)],
    ["CASS", sum("cass")], ["Diferență CASS", plain(p.cass_difference)], ["Sumă netaxabilă din salariul minim", sum("tax_free")], ["Deduceri personale", sum("deduction")],
    ["Bază impozit", sum("base")], ["Impozit", sum("tax")], ["Salariu net", sum("salary_net")], ["Avans", sum("advance")],
    ...byName(kept(withheld), (w) => w.from_pay).map(([name, value]) => [`Reținere: ${name}`, value]), ["Total rețineri", sum("retained")],
    ["Rest de plată", sum("rest")], ["CAM", plain(p.cam)], ["CAS condiții deosebite 4%", plain(p.cas_hard)], ["CAS condiții speciale 8%", plain(p.cas_special)]];
  return [sheet(["Indicator", "Suma"], given(rows))];
}

/** The documents of `Tipărire`. Each takes the payroll, the lines to print and what else is known. */
const printouts = {
  stat: ["Stat de plată", (p, lines, known) => [
    el("p", {}, `Stat nr. ${p.number}. Ore lucrătoare: ${p.hours}. Data plății: ${roDate(p.payment_date)}.`),
    ...lines.map((l) => el("section", { class: "person" }, el("h3", {}, `${l.code} ${l.name} ${l.first_name}`), el("p", {}, personLine(l, known.people)),
      facts(lineFacts(p, l, known), 4), signature())),
    el("h3", {}, "Totaluri"),
    facts([["Venit brut realizat", money(sumOf(lines, "earned"))], ["CAS", money(sumOf(lines, "cas"))], ["CASS", money(sumOf(lines, "cass"))], ["Impozit", money(sumOf(lines, "tax"))],
      ["Salariu net", money(sumOf(lines, "salary_net"))], ["Avans", money(sumOf(lines, "advance"))], ["Rețineri", money(sumOf(lines, "retained"))], ["Rest de plată", money(sumOf(lines, "rest"))]], 4),
    el("h3", {}, "Contribuțiile societății"),
    facts([["CAM", money(p.cam)], ["CAS condiții deosebite 4%", plain(p.cas_hard)], ["CAS condiții speciale 8%", plain(p.cas_special)], ["Diferență CAS", money(p.cas_difference)], ["Diferență CASS", money(p.cass_difference)]], 3)]],
  advances: ["Listă de avansuri", (p, lines) => [sheet(["Cod", "Nume și prenume", "Avans", "Semnătura"],
    [...lines.filter((l) => cents(l.advance)).map((l) => [l.code, `${l.name} ${l.first_name}`, money(l.advance), ""]), ["", "TOTAL", money(sumOf(lines, "advance")), ""]])]],
  slips: ["Fluturași", (p, lines, known) => lines.map((l) => el("section", { class: "slip" },
    el("h2", {}, `${l.code} ${l.name} ${l.first_name}, ${monthTitle(p.month)}`),
    known.mail(l) ?? "", el("p", {}, personLine(l, known.people)), facts(lineFacts(p, l, known), 3), signature()))],
  summary: ["Recapitulație", summary],
};

async function retentionsOf(slot, employee, reload) {
  const rows = (await book("GET", "/retentions")).filter((r) => r.employee === employee.employee);
  records(slot, {
    title: `Rețineri: ${employee.name} ${employee.first_name}`, path: "/retentions", rows, reload,
    columns: [text("Denumire reținere", "name"), date("De la", "from"), { title: "Până la", show: (r) => (r.to ? roDate(r.to) : "") },
      { title: "Procent", num: true, show: (r) => (Number(r.percent) ? short(r.percent) : "") },
      { title: "Aplicat la", show: (r) => labelOf(bases, r.applied) }, sum("Sumă fixă", "amount"),
      { title: "Reținut din", show: (r) => labelOf(sources, r.source) }, text("Cont", "account"), sum("Suma totală", "total")],
    blank: () => ({ name: "", from: app.payrollMonth ? `${app.payrollMonth}-01` : newDate(), to: null, percent: "0.00", applied: "salary", amount: "0.00", source: "net", account: null, total: "0.00" }),
    // As the reference program, a retention is a percentage or a fixed sum: typing one empties the other.
    fields: (r) => [field("Denumire reținere", "name", r.name, { required: true }), must(day("De la", "from", r.from)), day("Până la", "to", r.to),
      field("Procent", "percent", short(r.percent), { inputmode: "decimal", oninput: (e) => { e.target.form.elements.amount.value = "0"; } }), choice("Aplicat la", "applied", bases, r.applied),
      field("Sumă fixă (lunară)", "amount", short(r.amount), { inputmode: "decimal", oninput: (e) => { e.target.form.elements.percent.value = "0"; } }), choice("Reținut din", "source", sources, r.source),
      field("Cont", "account", r.account ?? "", { list: "account-list" }), field("Sumă totală reținută", "total", short(r.total), { inputmode: "decimal" })],
    read: (v) => {
      if (!cents(typed(v.percent)) && !cents(typed(v.amount))) throw wrong(slot.querySelector("[name=percent]"), "Completați „Procent” sau „Sumă fixă (lunară)”");
      return { ...v, employee: employee.employee, to: v.to || null, percent: typed(v.percent), amount: typed(v.amount), total: typed(v.total), account: v.account || null };
    },
  });
}

const employeeColumns = [text("Cod", "code"), text("Nume", "name"), text("Prenume", "first_name"), text("Punct de lucru", "work_point"), text("Cod COR", "cor_code"),
  text("Funcție", "job"), { title: "Data angajării", show: (e) => roDate(e.hired), sort: (e) => e.hired }, { title: "Tip", show: (e) => labelOf(contracts, e.contract) },
  flag("Funcție bază", "main_job"), { title: "Normă pe zi", num: true, show: (e) => e.daily_hours }, count("Ore pe lună", "monthly_hours"),
  { title: "CAS individuală", show: (e) => labelOf(casKinds, casKind(e)) }, { title: "Zile CO/an", num: true, show: (e) => e.leave_days },
  { title: "Tip salariu", show: (e) => labelOf(salaryKinds, e.salary_kind) }, sum("Avans", "advance"), sum("Salariu brut", "salary"), sum("Salariu orar", "hourly"),
  text("CNP", "cnp"), text("Județ", "county"), text("Localitate", "city"), text("Strada", "street"), text("Nr.", "street_number"), text("Cod poștal", "postal_code"),
  text("Bl.", "block"), text("Sc.", "staircase"), text("Et.", "floor"), text("Ap.", "apartment"), text("Sect.", "sector"), text("Telefon", "phone"),
  text("Țara domiciliu", "country"), text("Naționalitate", "nationality"), text("Nr. contract", "contract_number"),
  { title: "Data contract", show: (e) => (e.contract_date ? roDate(e.contract_date) : "") }, text("Casa de sănătate", "health_house")];

/** Fields of an employee that a contract of this type does not have. */
const onlyPermanent = ["base_is_salary", "start_hour", "end_hour"];
const notForOthers = ["daily_hours", "monthly_hours", "leave_days", "advance", "no_cam", "pensioner"];
const assimilated = ["collaborator", "administrator", "assimilated"];
const hiddenFor = (contract) => new Set(contract === "permanent" ? [] : assimilated.includes(contract) ? onlyPermanent : [...onlyPermanent, ...notForOthers]);

const newEmployee = () => ({
  name: "", first_name: "", work_point: "", cor_code: "", job: "", hired: newDate(), contract: "permanent", main_job: true, daily_hours: 8, monthly_hours: 0,
  cas_due: true, leave_days: 20, salary_kind: "monthly", advance: "0.00", salary: "0.00", hourly: "0.00", country: "RO", nationality: "Română",
  taxed: true, dependants: [], bonuses: [],
});

const addressFields = [["cnp", "CNP"], ["county", "Județ"], ["city", "Localitate"], ["street", "Strada"], ["street_number", "Nr."], ["postal_code", "Cod poștal"],
  ["block", "Bl."], ["staircase", "Sc."], ["floor", "Et."], ["apartment", "Ap."], ["sector", "Sect."], ["phone", "Telefon"], ["country", "Țara domiciliu"], ["nationality", "Naționalitate"]];
const cardTexts = [["id_card", "CI serie+nr."], ["id_card_by", "eliberată de"]];
const detailTexts = [["email", "Email"], ["start_hour", "Ora început activitate", { placeholder: "ex. 08:00" }], ["end_hour", "Ora sfârșit activitate", { placeholder: "ex. 16:00" }]];
const detailFlags = [["pensioner", "Pensionar"], ["no_cam", "Fără CAM"], ["no_health", "Fără contrib. sănătate"],
  ["base_is_salary", "Baza contribuții egală cu salariul"], ["account_542", "Generează analitic la 542"]];

/** The fiscal code of each employee's branch, when the company has branches. */
async function branchColumn() {
  if (!app.options.has_branches) return [];
  const [offices, assigned] = await Promise.all(["/branches", "/employee-branches"].map((path) => book("GET", path)));
  const of = new Map(assigned);
  return [{ title: "Cod fiscal filială", show: (e) => offices.find((b) => b.id === of.get(e.id))?.tax_code ?? "" }];
}

async function employees(root) {
  const [rows, wages, activities] = await Promise.all(["/employees", "/minimum-wages", "/groups/activities"].map((path) => book("GET", path)));
  const filiale = await branchColumn();
  // The column shows once an activity is defined, as in the reference program.
  const shares = activities.length ? await book("GET", "/employee-activities") : [];
  const activityColumn = { title: "Activitate", show: (e) => shares.find((s) => s.employee === e.id)?.activities ?? "" };
  const month = app.closing?.month ?? iso(today).slice(0, 7);
  const minimum = cents(wages.filter((w) => w.month <= month).at(-1)?.amount ?? "0");
  let selected = null;
  const holder = el("div");
  const below = el("div", { class: "holder" });
  const chosen = (work) => () => (selected ? work(selected) : say("Selectați un salariat", true));
  const edit = async (e) => {
    const [payment, { salaryExemptions }, setup] = await Promise.all([paymentFields(e), book("GET", "/fiscal-codes"), e.id ? book("GET", `/employees/${e.id}/setup`) : null]);
    // Without a reason, as a taken company can have it, the employee stays untaxed until one is chosen.
    const exempt = setup?.setup.exemption || (e.taxed === false ? "-" : "");
    const exemptions = exempt === "-" ? [...salaryExemptions, ["-", "Neimpozitat (motiv necompletat)"]] : salaryExemptions;
    const form = el("form", { class: "form" });
    const search = occupationSearch((o) => { form.querySelector("[name=cor_code]").value = o.code; });
    const dependants = el("fieldset", {}, el("legend", {}, "Persoane în întreținere"));
    const addDependant = (d = {}) => {
      const line = el("div", { class: "bar dependant" },
        ...[["name", "Nume", {}], ["first_name", "Prenume", {}], ["cnp", "CNP", {}], ["from", "Data început", { type: "date" }], ["to", "Data sfârșit", { type: "date" }]]
          .map(([key, label, props]) => el("label", {}, label, el("input", { "data-line": key, value: d[key] ?? "", required: key === "name", ...props }))),
        el("label", { class: "check" }, el("input", { type: "checkbox", "data-line": "pupil", checked: Boolean(d.pupil) }), "Școlar"),
        button("Elimin persoana", () => line.remove()));
      dependants.append(line);
      return line;
    };
    const adder = el("div", { class: "bar" }, button("Persoană _nouă", () => addDependant().querySelector("input").focus()));
    dependants.append(adder);
    (e.dependants ?? []).forEach(addDependant);
    const contract = choice("Tip", "contract", contracts, e.contract);
    const hide = (kind) => {
      const hidden = hiddenFor(kind);
      for (const node of form.querySelectorAll("[name]")) if ([...onlyPermanent, ...notForOthers].includes(node.name)) node.closest("label").hidden = hidden.has(node.name);
    };
    contract.addEventListener("change", (event) => {
      const kind = event.target.value;
      form.querySelector("[name=main_job]").checked = kind === "permanent";
      // As the reference program: leave is for employees, and a lease or an association owes no CAS.
      const leave = form.querySelector("[name=leave_days]");
      if (kind !== "permanent") leave.value = "0";
      else if (leave.value === "0") leave.value = "20";
      form.querySelector("[name=cas]").value = ["lease", "association"].includes(kind) ? "none" : "normal";
      hide(kind);
    });
    form.append(
      field("Cod", "code", e.code ?? await nextCode("employees"), { readonly: Boolean(e.id) }),
      ...texts([["name", "Nume"], ["first_name", "Prenume"], ["work_point", "Punct de lucru"], ["cor_code", "Cod COR", { placeholder: "vezi jos", title: "6 cifre: căutați ocupația în caseta de sub rând" }], ["job", "Funcție"]], e),
      must(day("Data angajării", "hired", e.hired)), contract, check("Funcție de bază", "main_job", e.main_job),
      choice("Normă pe zi", "daily_hours", [8, 7, 6, 5, 4, 3, 2, 1, 0].map((h) => [String(h), String(h)]), String(e.daily_hours)),
      field("Ore pe lună", "monthly_hours", e.monthly_hours, { inputmode: "numeric", oninput: digitsOnly, title: "Se scrie numai când norma pe zi este 0" }),
      choice("CAS individuală", "cas", casKinds, casKind(e)),
      field("Zile CO/an", "leave_days", e.leave_days, { inputmode: "numeric", oninput: digitsOnly }),
      choice("Tip salariu", "salary_kind", salaryKinds, e.salary_kind),
      ...[["advance", "Avans"], ["salary", "Salariu brut"], ["hourly", "Salariu orar"]].map(([key, label]) => field(label, key, short(e[key]), { inputmode: "decimal" })),
      ...texts([["contract_number", "Nr. contract"]], e), day("Data contract", "contract_date", e.contract_date),
      ...texts(addressFields, e), field("Casa de sănătate", "health_house", e.health_house ?? "", { placeholder: "județul societății" }),
      // The first of what stands under the row, near the code that it fills.
      search,
      el("fieldset", {}, el("legend", {}, "Detalii"), choice("Impozitat", "exemption", exemptions, exempt), ...detailFlags.map(([key, label]) => check(label, key, Boolean(e[key]))),
        newLine(), ...texts(cardTexts, e), day("la data", "id_card_date", e.id_card_date), newLine(), ...texts(detailTexts.slice(1), e),
        newLine(), ...payment.nodes, ...texts(detailTexts.slice(0, 1), e), day("Ultima zi de lucru", "last_day", e.last_day)),
      dependants,
      el("div", { class: "bar" }, save(async () => {
        const v = values(form);
        if (v.contract === "collaborator" && e.contract !== "collaborator"
          && !(await ask("Colaboratori mai pot fi numai cenzorii sau membrii consiliului de administrație. Sunteți sigur?", true))) return;
        const { exemption, cas, ...typedIn } = v;
        const body = {
          ...typedIn, id: 0, taxed: exemption === "", hired: v.hired || null, contract_date: v.contract_date || null, last_day: v.last_day || null, id_card_date: v.id_card_date || null,
          daily_hours: Number(v.daily_hours), monthly_hours: Number(v.monthly_hours), cas_due: cas !== "none", conditions: cas === "none" ? "normal" : cas, leave_days: Number(v.leave_days),
          advance: typed(v.advance), salary: typed(v.salary), hourly: typed(v.hourly), bonuses: e.bonuses,
          dependants: [...dependants.querySelectorAll(".dependant")].map((line) => {
            const read = Object.fromEntries([...line.querySelectorAll("[data-line]")].map((i) => [i.dataset.line, i.type === "checkbox" ? i.checked : i.value.trim()]));
            return { ...read, from: read.from || null, to: read.to || null };
          }),
        };
        delete body.card_iban;
        const saved = await book(e.id ? "PUT" : "POST", e.id ? `/employees/${e.id}` : "/employees", body);
        await payment.save(saved.id);
        if (exemption !== "-" && exemption !== exempt) {
          const { setup: kept } = await book("GET", `/employees/${saved.id}/setup`);
          await book("PUT", `/employees/${saved.id}/setup`, { ...kept, exemption });
        }
        await open("employees");
        say(`Salvat: ${saved.code} ${saved.name} ${saved.first_name}`);
      }), cancel(holder)));
    // What the program asks for depends on the kind of contract, of pay and of working day.
    const needs = () => {
      const v = values(form);
      const outside = otherContracts.some(([kind]) => kind === v.contract);
      const needed = { salary: outside, hourly: v.salary_kind === "hourly", monthly_hours: v.daily_hours === "0" };
      for (const [name, on] of Object.entries(needed)) form.querySelector(`[name=${name}]`).required = on;
    };
    form.addEventListener("change", needs);
    needs();
    holder.replaceChildren(form);
    hide(e.contract);
    await addressHelpers(form);
    // The box stands under the column that it fills, while the row is not scrolled.
    const code = form.querySelector("[name=cor_code]").closest(".cell");
    if (code) search.style.paddingLeft = `${Math.max(0, code.getBoundingClientRect().left - search.querySelector("input").getBoundingClientRect().left)}px`;
    form.querySelector("[name=name]").focus();
  };

  /** `Situație concedii de odihnă` of a year: in each month the leave days over the worked ones. */
  const leaveStatus = async (year = Number(month.slice(0, 4))) => {
    const status = await book("GET", `/leave-status${query({ year })}`);
    const picker = field("Anul", "year", year, { type: "number", min: 2025, max: 2100 });
    picker.addEventListener("change", guarded((e) => leaveStatus(Number(e.target.value) || year)));
    below.replaceChildren(el("h2", {}, `Situație concedii de odihnă ${year}`),
      el("div", { class: "bar" }, picker, button("Tipărire", () => print()), cancel(below)),
      el("div", { class: "printout" }, status.length ? el("p", {}, `Zile lucrătoare în an: ${status[0].year_days}`) : null,
        grid([text("Cod", "code"), text("Salariat", "name"),
          ...monthNames.map((name, i) => ({ title: name.slice(0, 3), num: true, show: (r) => (r.worked_months[i] ? `${r.months[i]}/${r.worked_months[i]}` : "") })),
          { title: "Total", num: true, show: (r) => r.taken }, { title: "Nr. zile pe an", num: true, show: (r) => r.yearly },
          { title: "Zile lucrate", num: true, show: (r) => r.worked }, { title: "Zile după timpul lucrat", num: true, show: (r) => r.entitled },
          { title: "Zile rămase", num: true, show: (r) => r.remaining }], status)));
  };

  const twoYearsAgo = iso(new Date(today.getFullYear() - 2, today.getMonth(), today.getDate()));
  const state = app.employeeList ??= { active: "", contract: "", details: false };
  const shown = rows.filter((e) => {
    const gone = Boolean(e.last_day && e.last_day < iso(today));
    return (!state.contract || e.contract === state.contract) && (!state.active || (state.active === "inactive") === gone) && (state.active !== "old" || e.hired < twoYearsAgo);
  });
  // What stands under the list, for the chosen employee: the last day and those he maintains.
  const last = field("Ultima zi de lucru", "leaves_on", "", { type: "date", disabled: true });
  const lastDay = last.querySelector("[name]");
  let under = null;
  lastDay.addEventListener("change", guarded(async () => {
    if (!under || (under.last_day ?? "") === lastDay.value) return;
    await book("PUT", `/employees/${under.id}`, { ...under, id: 0, code: "", last_day: lastDay.value || null });
    await open("employees");
    say(lastDay.value ? `Ultima zi de lucru a fost salvată: ${under.name} ${under.first_name}, ${roDate(lastDay.value)}` : `${under.name} ${under.first_name} nu mai are ultimă zi de lucru`);
  }));
  const family = el("div", { class: "family" });
  const purpose = el("p", {});
  const whose = el("strong", {});
  const familyOf = async (e) => {
    under = e;
    whose.textContent = e ? `${e.code} ${e.name} ${e.first_name}` : "Niciun salariat ales";
    lastDay.value = e?.last_day ?? "";
    lastDay.disabled = !e;
    // As the reference program: who is not paid on the payroll has the register there, and maintains nobody.
    const outside = e && otherContracts.some(([kind]) => kind === e.contract);
    purpose.textContent = !outside ? "Introduceți în tabelul alăturat persoanele aflate în întreținerea salariatului selectat."
      : e.contract === "day_labourer" ? "Introduceți în tabelul alăturat pozițiile din Registrul zilierilor." : "Introduceți în tabelul alăturat datele la care s-au realizat venituri.";
    if (outside) return personRegister(family, e);
    let person = null;
    const open_ = async (work) => { if (!e) return say("Selectați un salariat", true); await edit(e); work(holder.querySelector(".form")); };
    const needs = (work) => () => (person ? work() : say("Selectați o persoană", true));
    family.replaceChildren(
      el("div", { class: "bar" },
        button("Adaug persoană", () => open_((form) => [...form.querySelectorAll("button")].find((b) => b.textContent === "Persoană nouă")?.click())),
        button("Modific persoana", needs(() => open_((form) => form.querySelectorAll(".dependant")[e.dependants.indexOf(person)]?.querySelector("input").focus()))),
        button("Șterg persoana", needs(async () => {
          if (!(await ask(`Ștergeți ${person.name} ${person.first_name} din persoanele în întreținere?`))) return;
          await book("PUT", `/employees/${e.id}`, { ...e, id: 0, code: "", dependants: e.dependants.filter((d) => d !== person) });
          await open("employees");
        }))),
      grid([text("Nume", "name"), text("Prenume", "first_name"), text("CNP", "cnp"), { title: "Data început", show: (d) => (d.from ? roDate(d.from) : "") },
        { title: "Data sfârșit", show: (d) => (d.to ? roDate(d.to) : "") }, flag("Școlar", "pupil")], e?.dependants ?? [], { remember: (d) => { person = d; } }));
  };
  const side = el("aside", { class: "details" });
  const showSide = async () => {
    if (!state.details) return;
    if (selected) await setupWindow(side, selected); else side.replaceChildren(el("p", { class: "note" }, "Selectați un salariat."));
  };
  const details = detailsButton(side, state, showSide);
  // The panel is about the chosen employee, so it goes before a new one is typed.
  const add = async () => {
    if (!(await leave({ root: side }))) return;
    details.close();
    side.replaceChildren();
    await edit(newEmployee());
  };
  const table = grid([...employeeColumns, ...filiale, ...(activities.length ? [activityColumn] : [])], shown, {
    selected: (e) => e.id === state.id,
    onselect: guarded(async (e) => { selected = e; state.id = e.id; below.replaceChildren(); await familyOf(e); await showSide(); }),
    rowClass: (e) => (e.last_day && e.last_day < iso(today) ? "gone" : e.hired < twoYearsAgo && e.salary_kind === "monthly" && cents(e.salary) === minimum ? "direct" : ""),
  });
  selected = shown.find((e) => e.id === state.id) ?? null;
  await familyOf(selected);
  await showSide();
  const pick = (key, options) => el("select", { "aria-label": key === "active" ? "Filtrare salariați" : "Filtrare tipuri", onchange: guarded(async (event) => { state[key] = event.target.value; await open("employees"); }) },
    ...options.map(([value, label]) => el("option", { value, selected: value === state[key] }, label)));
  show(root, "Salariați",
    el("div", { class: "bar" },
      button("_Adaug", add),
      button("_Modific", chosen(edit)),
      button("_Șterg", chosen(async (e) => {
        if (!(await ask(`Ștergeți ${e.code} ${e.name} ${e.first_name}?`))) return;
        await book("DELETE", `/employees/${e.id}`);
        await open("employees");
      })),
      button("Simulare calcul salariu", () => simulationWindow(root, month, rows, selected)),
      details,
      button("Sporuri permanente", chosen((e) => bonusWindow(below, e))),
      button("Concedii", chosen((e) => openLeaves(e.id))),
      button("Situație", chosen((e) => summaryWindow(below, e))),
      button("Situație C.O.", () => leaveStatus()),
      ...employeeFileButtons({ chosen, below, reload: () => open("employees") }),
      quickSearch(() => table)),
    el("span", { class: "narrow" }, "Filtrare:", pick("active", [["", "(toți)"], ["active", "Activi"], ["inactive", "Inactivi"], ["old", "Activi >2 ani"]]), pick("contract", [["", "Toate tipurile"], ...contracts])),
    holder, sided(table, side, state),
    below, el("div", { class: "under apart" }, el("div", { class: "last" }, whose, last, el("p", { class: "note" }, "Data se salvează imediat ce o schimbați.")), purpose, family));
  // What stands under the list is of the chosen one, so it rests while a record is typed.
  new MutationObserver(() => {
    const typing = Boolean(holder.querySelector("form"));
    for (const part of root.querySelectorAll(":scope > .apart")) part.inert = typing;
  }).observe(holder, { childList: true });
}

/** A sum of the head, which also counts the other persons of the month. */
const ofHead = (title, key) => ({ title, num: true, show: (p) => money(p.head[key]), sort: (p) => cents(p.head[key]) });
/** The reference program shows this column only when there is something in it. */
const employerCas = (p) => cents(p.cas_hard) + cents(p.cas_special);
const payrollColumns = (rows) => [{ title: "Nr.", num: true, show: (p) => p.number }, { title: "Luna", show: (p) => monthNames[Number(p.month.slice(5)) - 1], sort: (p) => p.month },
  { title: "An", show: (p) => p.month.slice(0, 4) }, { title: "Data plății", show: (p) => roDate(p.payment_date), sort: (p) => p.payment_date },
  { title: "Ore lucr.", num: true, show: (p) => p.hours }, ofHead("Chelt. cu salariile", "gross"), sum("Avans", "advance"), ofHead("CAS", "cas"), ofHead("CASS", "cass"),
  ofHead("Impozit", "tax"), ...(rows.some(employerCas) ? [{ title: "CAS angajator", num: true, show: (p) => money(money2(employerCas(p))), sort: employerCas }] : []), { title: "CAM", num: true, show: (p) => money(((cents(p.cam) - cents(p.cam_other)) / 100).toFixed(2)), sort: (p) => cents(p.cam) - cents(p.cam_other) },
  sum("CAM alte categorii", "cam_other"), sum("Diferență CAS", "cas_difference"), sum("Diferență CASS", "cass_difference"),
  sum("CM angajator", "sick_employer"), sum("CM FNUASS", "sick_fund"), flag("Validat", "validated")];

/** What a yellow cell shows and reads: money, or a whole number. */
const amountCell = { shown: (v) => plain(v), sort: (v) => cents(v), given: (v) => short(v), read: (t) => (t.trim() ? typed(t) : null) };
const numberCell = { shown: (v) => v || "", sort: (v) => v, given: (v) => String(v), read: (t) => (t.trim() ? Number(t) : null) };

/** A yellow cell: a double click types a value that holds for this month only. */
function yellow(title, key, save, kind = amountCell) {
  return { title, num: true, sort: (l) => kind.sort(l[key]), show: (l) => el("span", { class: "yellow", title: save ? "Dublu clic pentru a modifica" : null, ondblclick: save && ((e) => {
    e.stopPropagation();
    const input = el("input", { "aria-label": `${title} ${l.name}`, value: kind.given(l[key]), inputmode: "decimal", size: 8 });
    input.addEventListener("keydown", (event) => {
      if (event.key === "Escape") return input.replaceWith(String(kind.shown(l[key])));
      if (event.key === "Enter") guarded(() => save(l, kind.read(input.value)))(event);
    });
    e.target.replaceChildren(input);
    input.focus();
  }) }, kind.shown(l[key])) };
}

const lineColumns = (lines, save, override) => {
  const total = (title, key) => sum(title, key, lines);
  // The other yellow cells keep their totals; an emptied one is computed again.
  const over = (column, key, field, kind) => ({ ...column, ...yellow(column.title, key, override && ((l, value) => override(l, { [field]: value })), kind) });
  return [text("Cod", "code"), text("Nume", "name"), text("Prenume", "first_name"), over({ title: "Normă" }, "norm", "norm", numberCell),
    yellow("Salariu de încadrare", "salary", save && ((l, value) => save(l, { salary: value }))), total("Sporuri permanente", "permanent"), total("Rețineri din brut", "retained_gross"), over(total("Rețineri din bază", "retained_base"), "retained_base", "held_base"), over(count("Timp lucrat", "hours"), "hours", "hours", numberCell),
    total("Salariu af. timp lucrat", "salary_worked"), over(total("Sporuri", "extras"), "extras", "extras"), over(count("Ore con.", "leave_hours"), "leave_hours", "leave_hours", numberCell), over(total("Concediu odihnă", "leave_pay"), "leave_pay", "leave_pay"), total("Șomaj tehnic", "technical_pay"),
    total("Total salariu", "own_total"), count("Ore CM", "sick_hours"), total("CM - FS impozitat", "sick_employer"), total("Total venit", "gross"), total("CM - CCI impozitat", "sick_taxed"), total("CM - CCI neimpozitat", "sick_free"), total("Netaxabil", "tax_free"),
    total("Venit brut realizat", "earned"), total("CAS", "cas"), total("CASS", "cass"), total("Venit net", "net_income"), total("Deduceri", "deduction"),
    total("Venit bază calcul", "base"), total("Impozit", "tax"), total("Salariu net", "salary_net"),
    yellow("Avans", "advance", save && ((l, value) => save(l, { advance: value }))), over(total("Rețineri", "retained"), "retained", "held"), total("Rest plată", "rest")];
};

/** The medical leave codes whose indemnity is not taxed. */
const untaxed = new Set(["08", "09", "15", "17", "91", "92"]);
const money2 = (value) => (value / 100).toFixed(2);

/** A small form over the window starts in its first field, and Tab goes round it. */
function hold(form) {
  form.addEventListener("keydown", (event) => {
    if (event.key !== "Tab") return;
    const stops = [...form.querySelectorAll("input, button")].filter((node) => node.tabIndex >= 0 && !node.disabled);
    const [end, next] = event.shiftKey ? [stops[0], stops.at(-1)] : [stops.at(-1), stops[0]];
    if (event.target !== end) return;
    event.preventDefault();
    next.focus();
  });
  form.querySelector("input").focus();
}

async function payroll(root) {
  const rows = await book("GET", "/payrolls");
  let current = rows.find((p) => p.id === app.payrollId) ?? rows.at(-1) ?? null;
  // A holder, so that the frame does not place the buttons of the lines again when a form comes.
  const holder = el("div", { class: "holder" });
  const below = el("div", { class: "holder" });
  const detail = el("div", { class: "detail-lines" });
  const reload = () => open("payroll");
  // The lines are of another payroll than the one that is added, so they rest meanwhile.
  new MutationObserver(() => { detail.inert = Boolean(holder.querySelector("form")); }).observe(holder, { childList: true });

  const add = () => {
    const last = rows.at(-1)?.month;
    const after = last && iso(new Date(Number(last.slice(0, 4)), Number(last.slice(5)), 1)).slice(0, 7);
    const form = el("form", { class: "form" }, field("Luna", "month", after ?? app.closing.month, { type: "month", required: true }), field("Data plății", "payment_date", "", { type: "date" }));
    form.append(el("div", { class: "bar" }, save(async () => {
      const v = values(form);
      const made = await book("POST", "/payrolls", { month: v.month, payment_date: v.payment_date || null });
      app.payrollId = made.id;
      await reload();
      say(`Statul nr. ${made.number} a fost adăugat`);
    }), cancel(holder)));
    holder.replaceChildren(form);
    hold(form);
  };

  const selected = (work) => () => (current ? work(current) : say("Selectați un stat", true));
  const change = selected((p) => {
    const form = el("form", { class: "form" }, day("Data plății", "payment_date", p.payment_date));
    form.append(el("div", { class: "bar" }, save(async () => {
      await book("PUT", `/payrolls/${p.id}`, values(form));
      await reload();
    }), cancel(holder)));
    holder.replaceChildren(form);
    hold(form);
  });

  const paymentWindow = async (p) => {
    const proposal = await book("GET", `/payrolls/${p.id}/payment`);
    const when = field("Data plății", "date", proposal.date, { type: "date" });
    const lines = proposal.lines.map((due) => {
      const left = ((cents(due.total) - cents(due.paid)) / 100).toFixed(2);
      const treasury = el("input", { "aria-label": `Cont plată ${due.account}`, value: "5121", list: "account-list" });
      const value = el("input", { "aria-label": `Sumă de plată ${due.account}`, inputmode: "decimal" });
      const full = el("input", { type: "checkbox", "aria-label": `Integral ${due.account}`, disabled: cents(left) === 0, onchange: (e) => { value.value = e.target.checked ? left : ""; } });
      return { due, treasury, value, full };
    });
    const table = grid([{ title: "Document", show: () => proposal.document }, { title: "Cont", show: (l) => l.due.account }, { title: "Explicație", show: (l) => l.due.text },
      { title: "Sold cont", num: true, show: (l) => money(l.due.balance) }, { title: "Suma stat", num: true, show: (l) => money(l.due.total) },
      { title: "Cont plată", show: (l) => l.treasury }, { title: "Achitat", num: true, show: (l) => money(l.due.paid) },
      { title: "Integral", show: (l) => l.full }, { title: "Suma", show: (l) => l.value }], lines);
    below.replaceChildren(el("h2", {}, `Plată stat nr. ${p.number}`), el("div", { class: "bar" }, when), table,
      el("div", { class: "bar" }, save(async () => {
        const chosen = lines.filter((l) => cents(typed(l.value.value)) !== 0)
          .map((l) => ({ account: l.due.account, treasury: l.treasury.value.trim(), amount: typed(l.value.value) }));
        if (!chosen.length) return say("Completați suma de plată", true);
        await book("POST", `/payrolls/${p.id}/payment`, { date: values(when).date, lines: chosen });
        await paymentWindow(p);
        say("Plata a fost înregistrată");
      }), cancel(below)));
  };

  /** The data that only the file of declaration 112 needs. */
  const further112 = async (reload) => {
    const [saved, { insured, conditions }, employees] = await Promise.all(["/declarations/112/-", "/fiscal-codes", "/employees"].map((path) => book("GET", path)));
    const types = [["", "automat (salariat)"], ...insured.map(([code, name]) => [String(code), `${code} ${name}`])];
    return el("details", {}, el("summary", {}, "Date pentru fișierul XML"),
      fieldsForm("datele D112", "112", "-", [
        ...employees.map((e) => [`type:${e.id}`, `Tip asigurat: ${e.name} ${e.first_name}`, types]),
        ...motiveFields(employees), ...conditionFields(employees, conditions), ...detachedFields(employees),
        ["floor", "Diferențele CAS/CASS", [["", "Trebuie să fie cele din stat"], ["d112", "Se declară după regula D112"]]],
      ], saved, reload),
      el("div", { class: "bar" }, button("Revin la datele calculate", async () => {
        const typed = Object.keys(saved).filter((k) => /^(type|motive|conditions):/.test(k) || k === "floor");
        await book("PUT", "/declarations/112/-", Object.fromEntries(typed.map((k) => [k, ""])));
        await reload();
      })),
      coinsuredForm(employees, saved, reload));
  };
  const declaration = async (p) => {
    const reload = () => declaration(p);
    await d112Screen(below, p, { reload, further: [await further112(reload)] });
  };

  const buttons = {
    add: button("_Adaug", add),
    change: button("_Modific", change),
    remove: button("_Șterg", selected(async (p) => {
      if (!(await ask(`Ștergeți statul nr. ${p.number} din ${monthTitle(p.month)}?`))) return;
      await book("DELETE", `/payrolls/${p.id}`);
      await reload();
    })),
    validate: button("_Validez", selected(async (p) => {
      await book("POST", `/payrolls/${p.id}/validation`, {});
      await reload();
      say("Statul a fost validat");
    })),
    note: button("N._C....", selected(async (p) => {
      const entries = await book("GET", `/payrolls/${p.id}/entries`);
      below.replaceChildren(el("h2", {}, "Nota contabilă"), entryGrid(withHeaders(entries)));
    })),
    pay: button("_Plată...", selected(paymentWindow)),
    undo: button("_Devalidez", selected(async (p) => {
      await book("POST", `/payrolls/${p.id}/devalidation`, {});
      await reload();
    })),
    declaration: button("Declarația unică 112...", selected(declaration)),
    ...Object.fromEntries(Object.entries(printouts).map(([key, [title, build]]) => [key, button(title, selected(async (p) => {
      const [{ payroll: head, lines, people }, { parts, withheld }, { item_names: names }] = await Promise.all(
        [`/payrolls/${p.id}`, `/payrolls/${p.id}/parts`, "/payroll-settings"].map((path) => book("GET", path)));
      const mail = (l) => (key === "slips" && head.validated && people.find((x) => x.employee === l.employee)?.has_email ? mailButton(head.id, l.employee) : null);
      await preview(root, title, head, (kept) => build(head, kept, { people, parts, withheld, names, mail }), { lines, people });
    }))])),
    bonusList: button("Situație sporuri", selected((p) => statement(root, p, "bonus", false))),
    bonusSummary: button("Centralizator sporuri", selected((p) => statement(root, p, "bonus", true))),
    heldList: button("Situație rețineri", selected((p) => statement(root, p, "retention", false))),
    heldSummary: button("Centralizator rețineri", selected((p) => statement(root, p, "retention", true))),
    sickList: button("Lista CM", selected((p) => sickList(root, p))),
    sickSummary: button("Centralizator CM", selected((p) => sickSummary(root, p, true))),
    sickFull: button("Centralizator integral", selected((p) => sickSummary(root, p, false))),
    timesheet: button("Pontaj", selected((p) => timesheetScreen(root, p))),
    card: button("Card", selected((p) => cardWindow(below, p))),
    mails: button("Fluturași pe e-mail", selected((p) => saveDrafts(`/payrolls/${p.id}/mails`, {}))),
  };
  // A grey button says on its own why it is grey.
  const rest = (name, why) => Object.assign(buttons[name], { disabled: Boolean(why), title: why });
  const update = () => {
    const validated = Boolean(current?.validated);
    for (const name of ["change", "remove", "validate"]) rest(name, validated ? "Statul este validat. Apăsați întâi Devalidez" : "");
    for (const name of ["note", "pay", "card", "mails"]) rest(name, validated ? "" : "Se poate după validarea statului");
    rest("undo", validated ? "" : "Statul nu este validat");
  };

  const showLines = async () => {
    if (!current) return detail.replaceChildren(grid(lineColumns([], null, null), []));
    app.payrollId = current.id;
    app.payrollMonth = current.month;
    const [{ lines, people }, { settings }, sick] = await Promise.all([book("GET", `/payrolls/${current.id}`), book("GET", "/payroll-settings"), book("GET", `/payrolls/${current.id}/sick`)]);
    // The card file needs at least one bank account.
    if (current.validated && !people.some((p) => p.has_card)) rest("card", "Niciun salariat din stat nu are cont bancar (Salariați, Tip plată)");
    for (const l of lines) {
      const fund = (free) => money2(sick.filter((s) => s.employee === l.employee && untaxed.has(s.code) === free).reduce((all, s) => all + cents(s.fund) + cents(s.difference_fund), 0));
      Object.assign(l, { own_total: money2(cents(l.gross) - cents(l.sick_employer)), sick_taxed: fund(false), sick_free: fund(true) });
    }
    let line = null;
    const locked = current.validated;
    const onLine = (work) => () => (line ? work(line) : say("Selectați un salariat", true));
    const details = async (l) => {
      const inputs = [
        ["salary", "Salariu de încadrare (gol: din Salariați; tastat, fără suma netaxabilă automată)", l.input.salary === null ? "" : short(l.input.salary)],
        ["advance", "Avans (gol: din Salariați)", l.input.advance === null ? "" : short(l.input.advance)],
        ["absence_hours", "Absențe (ore)", l.input.absence_hours || "", { title: "Absențele nemotivate nu micșorează baza minimă de CAS și CASS. Dacă pentru ele contractul a fost suspendat (Codul muncii art. 51 alin. (2)), treceți-le la concediu fără plată" }],
        // As the reference program in days. A norm by month has no hours of a day.
        l.norm ? ["unpaid_hours", "Concediu fără plată (zile)", l.input.unpaid_hours ? String(Math.round((l.input.unpaid_hours / l.norm) * 100) / 100) : ""] : ["unpaid_hours", "Concediu fără plată (ore)", l.input.unpaid_hours || ""],
        ["technical_percent", `Șomaj tehnic % (gol: ${short(settings.technical)}${cents(l.technical_pay) ? `; acum ${money(l.technical_pay)} lei` : ""})`, l.input.technical_percent ? short(l.input.technical_percent) : ""],
        ["severance", "Salarii compensatorii", whole(l.input.severance)],
        ["vouchers", "Tichete (gol: din fereastra Tichete)", l.from_window || !cents(l.input.vouchers) ? "" : short(l.input.vouchers)],
        ["plan", "Realizare plan % (salariu în plan)", l.input.plan ? short(l.input.plan) : ""],
      ];
      const [hours, rights] = await Promise.all([hoursFields(current.id, l, settings), rightsFields(current.id, l, settings)]);
      // The item the program adds by itself for the minimum wage; unticking takes it off.
      const keep = cents(l.tax_free) || l.input.no_tax_free
        ? check(`Venituri fără contribuții din salariul minim${cents(l.tax_free) ? `: ${money(l.tax_free)}` : ""}`, "keep_tax_free", !l.input.no_tax_free) : null;
      const form = el("form", { class: "form" }, keep, ...inputs.map(([name, label, value, more]) => field(label, name, value, { inputmode: "decimal", ...more })), hours.node, rights.node);
      form.append(el("div", { class: "bar" }, save(async () => {
        const v = values(form);
        const body = { ...l.input, items: [...l.input.items] };
        for (const [name] of inputs) {
          if (["salary", "advance", "plan", "technical_percent"].includes(name)) body[name] = v[name] ? typed(v[name]) : null;
          else if (["vouchers", "severance"].includes(name)) body[name] = typed(v[name]);
          else if (name === "unpaid_hours" && l.norm) body[name] = Math.round(Number(v[name].replace(",", ".") || 0) * l.norm);
          else body[name] = Number(v[name] || 0);
        }
        if (keep) body.no_tax_free = !keep.querySelector("input").checked;
        hours.fill(body);
        rights.fill(body);
        await hours.save();
        await rights.save();
        await book("PUT", `/payrolls/${current.id}/lines/${l.employee}`, body);
        await reload();
        say("Linia a fost salvată");
      }), cancel(below)));
      below.replaceChildren(el("h2", {}, `Detalii: ${l.name} ${l.first_name}`), form);
      form.querySelector("input").focus();
    };
    const saveCell = async (l, changes) => {
      const body = { ...l.input, ...changes };
      await book("PUT", `/payrolls/${current.id}/lines/${l.employee}`, body);
      await reload();
    };
    const override = async (l, changes) => {
      const path = `/payrolls/${current.id}/lines/${l.employee}/override`;
      await book("PUT", path, { ...(await book("GET", path)), ...changes });
      await reload();
    };
    const table = grid(lineColumns(lines, locked ? null : saveCell, locked ? null : override), lines, { onselect: (l) => { line = l; below.replaceChildren(); }, total: lines });
    // The code and the name stay while the many figures are scrolled.
    pin(table, 3);
    detail.replaceChildren(el("h2", { class: "sr" }, `Salariați în statul nr. ${current.number}, ${monthTitle(current.month)}`),
      el("div", { class: "bar" },
        button("Act_ualizare date", async () => {
          await book("POST", `/payrolls/${current.id}/refresh`, {});
          await reload();
          say("Datele au fost actualizate");
        }, { disabled: locked, title: locked ? "Statul este validat. Apăsați întâi Devalidez" : "Citește din nou datele salariaților și recalculează statul. Ce ați modificat de mână în stat se păstrează" }),
        button("_Tichete", onLine((l) => ticketsWindow(below, root, current, l, { lines, people, done: reload }))),
        button("Rețineri", onLine((l) => retentionsOf(below, l, changed))),
        button("Concedii", onLine((l) => openLeaves(l.employee))),
        button("Detalii", onLine(details), { disabled: locked }),
        quickSearch(() => table)),
      table,
      el("p", { class: "note" }, locked ? "Statul este validat: pentru a modifica o celulă galbenă, apăsați întâi Devalidez."
        : "Galben: dublu clic pe celulă, scrieți valoarea, apoi Enter. Lăsată goală, revine la cea calculată."));
  };

  // Leave and retentions change the figures of an open payroll at once.
  const changed = async () => {
    if (!current.validated) await book("POST", `/payrolls/${current.id}/refresh`, {});
    await reload();
  };

  const table = grid([lockColumn, ...payrollColumns(rows)], rows, {
    selected: (p) => p.id === current?.id,
    onselect: guarded(async (p) => {
      current = p;
      holder.replaceChildren();
      below.replaceChildren();
      update();
      await showLines();
    }),
  });
  update();
  await showLines();
  show(root, "State salarii", el("div", { class: "bar" }, ...Object.values(buttons)), holder, table, below, payrollTabs("payroll"), detail);
}

const setupTabs = [["values", "Procente/sume"], ["accounts", "Conturi"], ["holidays", "Sărbători/Concedii medicale"], ["bonuses", "Sporuri permanente"]];
const accountLabels = [["expense", "Cheltuieli cu salariile"], ["salaries", "Salarii datorate"], ["tax", "Impozit"], ["cas", "CAS"], ["cass", "CASS"],
  ["cam_expense", "Cheltuieli CAM"], ["cam", "CAM datorată"], ["advances", "Avansuri"], ["retentions", "Rețineri"], ["cas_difference", "Cheltuieli diferență CAS"],
  ["cass_difference", "Cheltuieli diferență CASS"], ["sick_fund", "Creanță FNUASS"],
  ["sick_payable", "Indemnizații datorate"], ["voucher_expense", "Cheltuieli cu tichetele de masă și vacanță"], ["vouchers", "Tichete de masă și vacanță date"],
  ["benefit_expense", "Cheltuieli cu alte tichete și avantaje"], ["benefit", "Alte tichete date"], ["in_kind", "Avantaje în natură acordate"], ["redirected", "Impozit redirecționat"],
  ["other_expense", "Alte persoane: cheltuieli"], ["other_payable", "Alte persoane: sume datorate"], ["other_tax", "Alte persoane: impozit"], ["other_retentions", "Alte persoane: rețineri"],
  ["cam_other_expense", "Alte persoane: cheltuieli CAM"], ["cam_other", "Alte persoane: CAM datorată"], ["disability_expense", "Persoane cu handicap neangajate: cheltuieli"],
  ["disability", "Persoane cu handicap neangajate: datorat"],
  ["cas_employer_expense", "Cheltuieli CAS angajator (condiții deosebite sau speciale)"], ["cas_employer", "CAS angajator datorată"]];

async function payrollSetup(root) {
  const tab = app.setupTab ?? "values";
  const reload = () => open("payrollSetup");
  const tabs = el("div", { class: "bar" }, ...setupTabs.map(([key, label]) => button(label, async () => {
    app.setupTab = key;
    await reload();
  }, { "aria-pressed": String(key === tab) })));
  const content = el("div");
  const { settings } = await book("GET", "/payroll-settings");
  const keep = (changed) => book("PUT", "/payroll-settings", { ...settings, ...changed });
  const store = async (changed) => {
    await keep(changed);
    await reload();
    say("Configurarea a fost salvată");
  };

  if (tab === "values") {
    const form = el("form", { class: "form" },
      check("CAM și pe concediul medical suportat de angajator", "cam_on_sick", settings.cam_on_sick),
      field("Procent șomaj tehnic", "technical", short(settings.technical), { inputmode: "decimal" }));
    form.append(el("div", { class: "bar" }, button("_Salvez procentele", () => {
      const v = values(form);
      return store({ cam_on_sick: v.cam_on_sick, technical: typed(v.technical) });
    }, { class: "main" })));
    const [hours, rights] = await Promise.all([book("GET", "/hour-kinds"), book("GET", "/award-kinds")]);
    const wages = await book("GET", "/minimum-wages");
    const wageSlot = el("div");
    const wageForm = el("form", { class: "form" }, field("De la luna", "month", "", { type: "month", required: true }),
      field("Salariu minim brut", "amount", "", { inputmode: "decimal", required: true }), field("Actul normativ", "source", "", { required: true }));
    wageForm.append(el("div", { class: "bar" }, button("Adaug salariu minim", async () => {
      await book("PUT", "/minimum-wages", wageOf(wageForm, "salariul minim"));
      await reload();
    }), el("span", { class: "gap" }), button("Șterg salariul minim selectat", async () => {
      const row = wageSlot.querySelector('[aria-selected="true"] td')?.textContent;
      if (!row) return say("Selectați o linie", true);
      await book("DELETE", `/minimum-wages/${wages.find((w) => monthTitle(w.month) === row).month}`);
      await reload();
    })));
    wageSlot.append(grid([{ title: "De la luna", show: (w) => monthTitle(w.month), sort: (w) => w.month }, sum("Salariu minim", "amount"), text("Actul normativ", "source")], wages, {}));
    content.append(el("h2", {}, "Salariul minim brut pe țară"), wageSlot, wageForm,
      el("p", { class: "note" }, "Regimurile speciale pentru construcții și industria alimentară au fost abrogate de la 1 ianuarie 2025. Programul nu le aplică."),
      el("div", { class: "two-lists" }, hourKinds(settings, hours, keep, reload), rightKinds(settings, rights, keep, reload)),
      el("h2", {}, "Alte procente"), form, ...await setupExtras(reload));
  } else if (tab === "accounts") {
    const form = el("form", { class: "form" }, ...accountLabels.map(([key, label]) => field(label, key, settings.accounts[key], { list: "account-list" })));
    form.append(el("div", { class: "bar" }, save(() => store({ accounts: { ...settings.accounts, ...values(form) } }))));
    content.append(el("p", { class: "note" }, "Conturile notelor generate la validarea statului. FAAMBP nu are conturi proprii în planul de conturi OMFP 1802/2014: folosește conturile concediilor din fonduri."), form,
      el("h2", {}, "Modelul notelor"), journalTemplate(settings.accounts));
  } else if (tab === "holidays") {
    const year = app.holidayYear ?? Number((app.closing?.month ?? iso(today)).slice(0, 4));
    const days = await book("GET", `/holidays${query({ year })}`);
    let chosen = null;
    const form = el("form", { class: "form" }, field("Data", "date", "", { type: "date", required: true }), field("Denumire", "name", ""),
      choice("Zi", "free", [["1", "liberă"], ["0", "lucrătoare"]], "1"));
    form.append(el("div", { class: "bar" }, save(async () => {
      const v = values(form);
      await book("PUT", "/holidays", { date: v.date, name: v.name, free: v.free === "1" });
      await reload();
    }), button("Revin la calendarul legal", async () => {
      if (!chosen) return say("Selectați o zi", true);
      await book("DELETE", `/holidays/${chosen.date}`);
      await reload();
    })));
    const picker = el("input", { type: "number", min: 2025, max: 2099, value: year, onchange: guarded(async (e) => {
      app.holidayYear = Number(e.target.value) || year;
      await reload();
    }) });
    content.append(el("div", { class: "bar" }, el("label", {}, "Anul", picker)), form,
      grid([date("Data", "date"), text("Denumire", "name"), { title: "Zi", show: (h) => (h.free ? "liberă" : "lucrătoare") }], days, { remember: (h) => { chosen = h; } }),
      el("p", { class: "note" }, "O zi modificată de un administrator se aplică tuturor societăților. Procentul unui certificat se poate înlocui și pe certificat."),
      el("h2", {}, "Calendarul lunii"), calendar(days, reload), ...await sickPercents(reload));
  } else {
    content.append(await bonusKinds(reload), el("div", { class: "bar" }, button("Adaug clauza de mobilitate", async () => {
      await book("POST", "/mobility-clause", {});
      await reload();
      say("Clauza de mobilitate este în listă. Atribuiți-o din Salariați");
    })));
  }
  show(root, "Configurare salarii", tabs, content);
}

export const payrollScreens = { employees, payroll, payrollSetup };
