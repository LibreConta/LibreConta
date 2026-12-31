// The windows of the employee, of one payroll line, of the printed payroll documents and of
// the payroll setup beyond the first ones.
import { download } from "./tax.js";
import { amount, app, ask, book, button, cents, check, choice, date, el, field, grid, guarded, iso, money, monthTitle, open, query, roDate, say, short, show, text, today, typed, values, wrong } from "./ui.js";
import { mailState, sendPayslip } from "./mail.js";

const total = (rows, key) => (rows.reduce((s, r) => s + cents(r[key]), 0) / 100).toFixed(2);
const sumColumn = (title, key, rows) => amount(title, (r) => r[key], rows && (() => total(rows, key)));
const month = () => app.payrollMonth ?? app.closing?.month ?? iso(today).slice(0, 7);
const main = (label, work) => button(label, work, { class: "main" });
const cancel = (slot, props) => button("_Renunț", () => slot.replaceChildren(), props);
const lei = (value) => (value ? typed(value) : "0.00");
const blankable = (value) => (value && cents(value) ? short(value) : "");

/** The month, the sum and the act of a wage that is added; what is missing is said beside its field. */
export function wageOf(form, wage) {
  const { month, amount, source } = values(form);
  const sum = form.querySelector("[name=amount]");
  if (!month) throw wrong(form.querySelector("input.date.month"), `Alegeți luna de la care se aplică ${wage} („De la luna”)`);
  if (!(cents(typed(amount)) > 0)) throw wrong(sum, `Scrieți ${wage} în lei („${sum.closest("label").firstChild.textContent.trim()}”)`);
  if (!source.trim()) throw wrong(form.querySelector("[name=source]"), "Scrieți actul normativ („Actul normativ”)");
  return { month, amount: typed(amount), source };
}

/** A table made for printing: no sorting, no selection. */
export const sheet = (heads, rows) => el("table", {}, el("thead", {}, el("tr", {}, ...heads.map((h) => el("th", {}, h)))),
  el("tbody", {}, ...rows.map((cells) => el("tr", {}, ...cells.map((c) => el("td", {}, c instanceof Node ? c : String(c ?? "")))))));

// ---------------------------------------------------------------- Address and payment

/** `Județ` from the list and `Localitate` with the localities of that county. */
export async function addressHelpers(form) {
  const counties = await book("GET", "/counties");
  const county = form.querySelector("[name=county]");
  const city = form.querySelector("[name=city]");
  const options = el("datalist", { id: "locality-list" });
  const countyList = el("datalist", { id: "county-list" }, ...counties.map((c) => el("option", { value: c.name }, c.code)));
  county.setAttribute("list", "county-list");
  city.setAttribute("list", "locality-list");
  form.append(options, countyList);
  const load = async () => {
    const found = county.value ? await book("GET", `/localities${query({ county: county.value })}`) : [];
    options.replaceChildren(...found.map((l) => el("option", { value: l.name })));
  };
  county.addEventListener("change", guarded(load));
  await load();
}

/** The banks that a salary can be paid to, each under its name in `Tip plată` of the reference program. */
export const banks = [["BCR", "Card BCR"], ["CEC Bank", "Card CEC"], ["Banca Transilvania", "Card Transilvania"], ["Raiffeisen Bank", "Card Raiffeisen"], ["BRD", "Card BRD"],
  ["Alpha Bank", "Card Alpha Bank"], ["UniCredit Bank", "Card Unicredit"], ["ING Bank", "Card ING"], ["Exim Banca Românească", "Banca Românească"], ["First Bank", "First Bank"],
  ["OTP Bank", "OTP"], ["Libra Internet Bank", "Card Libra"], ["Garanti BBVA", "Card Garanti"], ["Intesa Sanpaolo", "Card Intesa"], ["Patria Bank", "Card Patria"],
  ["Salt Bank", "Card Salt"], ["Vista Bank", "Card Vista"], ["Revolut", "Card Revolut"]];

/** `Tip plată` and, for a bank, `Cont card`. The account is checked as an IBAN by the server. */
export async function paymentFields(employee) {
  const detail = employee.id ? await book("GET", `/employees/${employee.id}/detail`) : { iban: "", previous_years: 0, previous_months: 0, previous_days: 0 };
  const current = employee.payment_method ?? "";
  const options = [["Numerar", "Numerar"], ...banks, ["", ""]];
  if (current && !options.some(([v]) => v === current)) options.push([current, current]);
  const method = choice("Tip plată", "payment_method", options, current);
  const account = field("Cont card (IBAN)", "card_iban", detail.iban);
  const toggle = () => {
    const value = method.querySelector("select").value;
    account.hidden = !value || value === "Numerar";
  };
  method.addEventListener("change", toggle);
  toggle();
  return {
    nodes: [method, account],
    async save(id) {
      const iban = account.hidden ? "" : account.querySelector("input").value.trim();
      if (iban !== detail.iban && !account.hidden) await book("PUT", `/employees/${id}/detail`, { ...detail, iban });
    },
  };
}

// ---------------------------------------------------------------- Employee windows

/** `Detalii`: exemption, insured type, full norm, activities and the redirection of tax. */
export async function setupWindow(slot, e) {
  const [{ setup, exemptions, insured_types: types }, redirects] = await Promise.all([book("GET", `/employees/${e.id}/setup`), book("GET", "/tax-redirects")]);
  const activities = await book("GET", "/groups/activities").catch(() => []);
  const form = el("form", { class: "form" },
    choice("Impozitat", "exemption", exemptions, setup.exemption),
    choice("Salariat (tip asigurat D112)", "insured_type", [["", "automat, după tipul contractului"], ...types.map(([code, name]) => [String(code), `${code} ${name}`])], String(setup.insured_type ?? "")));
  // As the reference program, a job under 8 hours can have a shorter full norm: teachers, doctors, miners.
  if (e.contract === "permanent" && e.daily_hours !== 8) {
    form.append(choice("Norma întreagă a postului (ore pe zi)", "full", [["0", "8"], ...[7, 6].filter((h) => h >= e.daily_hours).map((h) => [String(h), String(h)])], String(setup.full_norm)));
  }
  const lines = el("fieldset", {}, el("legend", {}, "Activități / centre de profit (repartizarea salariului)"));
  const addActivity = (a = {}) => {
    const line = el("div", { class: "bar activity" }, choice("Activitate", "activity", activities.map((g) => [String(g.id), `${g.code} ${g.name}`]), String(a.activity ?? "")),
      field("Procent", "percent", a.percent ? short(a.percent) : "", { inputmode: "decimal" }),
      field("sau valoare din salariu", "value", "", { inputmode: "decimal" }),
      button("Elimin", () => {
        line.remove();
        // Nothing is typed, and still there is something to save.
        form.dataset.dirty = "1";
      }));
    // The names would collide with those of the form, so each line is read on its own.
    for (const node of line.querySelectorAll("[name]")) { node.dataset.line = node.name; node.removeAttribute("name"); }
    lines.append(line);
  };
  setup.activities.forEach(addActivity);
  lines.append(el("div", { class: "bar" }, button("Adaug activitate", () => addActivity())));
  if (activities.length) form.append(lines);

  const old = redirects.find((r) => r.employee === e.id);
  const redirect = el("fieldset", {}, el("legend", {}, "Redirecționare impozit (cel mult 3,5%, art. 123^1)"),
    field("Entitate beneficiară sau bursă", "r_name", old?.name ?? ""), field("Cod fiscal", "r_tax_code", old?.tax_code ?? ""), field("IBAN", "r_iban", old?.iban ?? ""),
    field("Procent din impozit", "r_percent", old ? blankable(old.percent) : "", { inputmode: "decimal" }), field("sau sumă lunară", "r_amount", old ? blankable(old.amount) : "", { inputmode: "decimal" }),
    field("De la", "r_from", old?.from ?? `${month()}-01`, { type: "date" }), field("Până la", "r_to", old?.to ?? `${Number(month().slice(0, 4)) + 1}-12-31`, { type: "date" }));
  form.append(redirect, el("div", { class: "bar" }, main("_Salvez", async () => {
    const v = values(form);
    const shares = [...lines.querySelectorAll(".activity")].map((line) => {
      const read = Object.fromEntries([...line.querySelectorAll("[data-line]")].map((i) => [i.dataset.line, i.value.trim()]));
      return { activity: Number(read.activity), percent: lei(read.percent), value: read.value ? typed(read.value) : null };
    });
    await book("PUT", `/employees/${e.id}/setup`, { exemption: v.exemption, insured_type: v.insured_type ? Number(v.insured_type) : null, full_norm: Number(v.full ?? 0), activities: activities.length ? shares : setup.activities });
    if (v.r_name || old) {
      await book("PUT", "/tax-redirects", { employee: e.id, name: v.r_name, tax_code: v.r_tax_code, iban: v.r_iban, percent: lei(v.r_percent), amount: lei(v.r_amount), from: v.r_from, to: v.r_to });
    }
    slot.replaceChildren();
    say("Detaliile au fost salvate");
  }), cancel(slot, { class: "sticky" })));
  slot.replaceChildren(el("h2", {}, `Detalii: ${e.name} ${e.first_name}`), form);
}

/** `Situație`: the summary payroll of one employee over a period, ready to print. */
export async function summaryWindow(slot, e) {
  const year = month().slice(0, 4);
  const from = field("De la luna", "from", `${year}-01`, { type: "month" });
  const to = field("Până la luna", "to", `${year}-12`, { type: "month" });
  const result = el("div");
  const load = async () => {
    const period = { from: values(from).from, to: values(to).to };
    const months = await book("GET", `/employees/${e.id}/months${query(period)}`);
    if (!months.length) return result.replaceChildren(el("p", { class: "note" }, "Salariatul nu apare în niciun stat din perioada aleasă."));
    const number = (title, value) => ({ title, num: true, show: (r) => value(r) || "" });
    const days = (title, hours) => number(title, (r) => r.norm && Math.round(hours(r) / r.norm));
    const figure = (title, key) => sumColumn(title, key, months);
    result.replaceChildren(el("div", { class: "printout" }, el("h2", {}, `${app.firm.name}: situația salariatului ${e.code} ${e.name} ${e.first_name}, ${monthTitle(period.from)} - ${monthTitle(period.to)}`),
      el("p", {}, `Contract nr. ${e.contract_number}${e.contract_date ? ` din ${roDate(e.contract_date)}` : ""}. Funcția: ${e.job}. CNP: ${e.cnp}.`),
      grid([{ title: "Luna", show: (r) => monthTitle(r.month), sort: (r) => r.month }, figure("Salariu de bază", "salary"), figure("Sporuri permanente", "permanent"),
        days("Zile lucr.", (r) => r.hours), number("Ore lucr.", (r) => r.hours), number("Ore supl.", (r) => r.overtime_hours), number("Ore noapte", (r) => r.night_hours),
        number("Ore abs.", (r) => r.absence_hours), days("Zile CFP", (r) => r.unpaid_hours), days("Zile CO", (r) => r.leave_hours), figure("Concediu de odihnă", "leave_pay"),
        figure("CM angajator", "sick_employer"), figure("CM FNUASS", "sick_fund"), figure("Tichete masă", "meal_vouchers"), figure("Tichete cadou", "gift_tickets"),
        figure("Venit brut", "gross"), figure("CAS", "cas"), figure("CASS", "cass"), figure("Deducere", "deduction"), figure("Venit bază calcul", "base"), figure("Impozit", "tax"),
        figure("Salariu net", "salary_net"), figure("Avans", "advance"), figure("Rețineri", "retained"), figure("Rest plată", "rest")], months, { total: months })));
  };
  for (const node of [from, to]) node.addEventListener("change", guarded(load));
  slot.replaceChildren(el("h2", {}, `Situație ${e.name} ${e.first_name}`), el("div", { class: "bar" }, from, to, button("Tipărire", () => print()), cancel(slot)), result);
  await load();
}

// ---------------------------------------------------------------- One payroll line

const ticketKinds = [["meal", "Tichete de masă"], ["gift", "Tichete cadou"], ["holiday", "Tichete de vacanță"], ["nursery", "Tichete de creșă"], ["cultural", "Tichete culturale"],
  ["benefit", "Avantaje în natură"], ["mobility", "Clauză de mobilitate"], ["sport", "Abonament sport"], ["tourism", "Servicii turistice"], ["food", "Hrană"], ["lodging", "Cazare"],
  ["others", "Alte avantaje"], ["present", "Cadouri"], ["aid", "Ajutoare"], ["education", "Educație timpurie"], ["transport", "Transport"]];
/** The holidays whose presents art. 76 (4) a) leaves untaxed. */
const occasions = [["", "fără ocazie (se impozitează)"], ["easter", "Paște"], ["christmas", "Crăciun"], ["faith", "sărbătoare similară a altui cult"], ["march8", "8 martie (angajate)"], ["june1", "1 iunie (copii minori)"]];
/** These are declared, and booked by the document that pays for them. */
const onlyDeclared = new Set(["others", "present", "aid", "education", "transport"]);
const ticketName = (t) => [...ticketKinds, ["other", "Alt bilet de valoare"]].find(([k]) => k === t.kind)[1] + (t.kind === "present" ? `, ${occasions.find(([k]) => k === t.occasion)[1]}` : "");
const ticketValue = (t) => (Number(t.count || 0) * cents(t.unit)) / 100;
const groupOf = (t) => (["meal", "holiday"].includes(t.kind) ? 0 : onlyDeclared.has(t.kind) ? 2 : 1);
const groupNames = ["Tichete de masă / Vacanță", "Alte tichete / Avantaje în natură", "Numai declarate"];
const groupSums = (rows) => groupNames.map((name, i) => [name, rows.filter((t) => groupOf(t) === i).reduce((s, t) => s + ticketValue(t), 0).toFixed(2)]);

/** The tickets of one person or of the whole payroll, ready to print. */
const printTickets = (root, payroll, rows, { lines, people }) => preview(root, "Situația tichetelor și avantajelor", payroll, (kept) => {
  const cells = kept.flatMap((l) => {
    const mine = rows.filter((t) => t.employee === l.employee);
    if (!mine.length) return [];
    const cnp = people.find((p) => p.employee === l.employee)?.cnp;
    return [...mine.map((t, i) => [i ? "" : `${l.name} ${l.first_name}${cnp ? ` (${cnp})` : ""}`, ticketName(t), t.note, t.count, money(t.unit), money(ticketValue(t).toFixed(2))]),
      ["", el("strong", {}, "Total"), "", "", "", el("strong", {}, money(mine.reduce((s, t) => s + ticketValue(t), 0).toFixed(2)))]];
  });
  const shown = rows.filter((t) => kept.some((l) => l.employee === t.employee));
  return [sheet(["Salariat", "Tip", "Explicație", "Număr", "Valoare unitară", "Total"], cells), ...groupSums(shown).filter(([, v]) => cents(v)).map(([name, v]) => el("p", {}, `${name}: ${money(v)}`))];
}, { lines: lines.filter((l) => rows.some((t) => t.employee === l.employee)), people });

/** `Tichete / Avantaje`: tickets and benefits in kind of one line. A validated payroll only shows them. */
export async function ticketsWindow(slot, root, payroll, line, { lines, people, done }) {
  const locked = payroll.validated;
  const all = () => book("GET", `/payrolls/${payroll.id}/tickets`);
  const saved = (await all()).filter((t) => t.employee === line.employee);
  const form = el("form", { class: "form" });
  const list = el("div", { class: "wide" });
  const totals = el("p", { class: "ticket-totals" });
  const readRows = () => [...list.querySelectorAll(".ticket")].map((row) => {
    const read = Object.fromEntries([...row.querySelectorAll("[data-line]")].map((i) => [i.dataset.line, i.value.trim()]));
    return { kind: read.kind, note: read.note, count: Number(read.count || 0), unit: lei(read.unit), occasion: read.kind === "present" ? read.occasion : "" };
  });
  // As the totals of the entries: 6422 for meals and holidays, 6421 for the rest.
  const sum = () => {
    const rows = readRows();
    [...list.querySelectorAll(".ticket")].forEach((row, i) => {
      row.querySelector("output").textContent = money(ticketValue(rows[i]).toFixed(2));
      row.querySelector('[data-line="occasion"]').closest("label").hidden = rows[i].kind !== "present";
    });
    totals.textContent = groupSums(rows).map(([name, v]) => `${name}: ${money(v)}.`).join(" ");
  };
  list.addEventListener("input", sum);
  const add = (t = { kind: "meal", note: "", count: 1, unit: "", occasion: "" }) => {
    const kinds = t.kind === "other" ? [...ticketKinds, ["other", "Alt bilet de valoare"]] : ticketKinds;
    const row = el("div", { class: "bar ticket" }, choice("Tip", "kind", kinds, t.kind), choice("Ocazia", "occasion", occasions, t.occasion), field("Număr", "count", t.count, { inputmode: "numeric" }),
      field("Valoare unitară", "unit", t.unit ? short(t.unit) : "", { inputmode: "decimal" }), el("label", {}, "Total", el("output")), field("Explicație", "note", t.note),
      locked ? null : button("Elimin", () => { row.remove(); sum(); }));
    for (const node of row.querySelectorAll("[name]")) { node.dataset.line = node.name; node.removeAttribute("name"); node.disabled = locked; }
    list.append(row);
    sum();
  };
  saved.forEach(add);
  sum();
  const before = JSON.stringify(readRows());
  const who = choice("Salariat", "person", lines.map((l) => [String(l.employee), `${l.name} ${l.first_name}`]), String(line.employee));
  who.addEventListener("change", guarded(async (event) => {
    if (JSON.stringify(readRows()) !== before && !(await ask("Renunțați la tichetele care nu sunt salvate?"))) { event.target.value = String(line.employee); return; }
    await ticketsWindow(slot, root, payroll, lines.find((l) => l.employee === Number(event.target.value)), { lines, people, done });
  }));
  const some = (work) => async () => {
    const rows = await all();
    return rows.length ? work(rows) : say("Statul nu are tichete sau avantaje", true);
  };
  form.append(list, totals, el("div", { class: "bar" }, ...(locked ? [] : [
    button("Adaug tichet", () => add()),
    main("_Salvez", async () => {
      await book("PUT", `/payrolls/${payroll.id}/lines/${line.employee}/tickets`, readRows());
      await done();
      say("Tichetele au fost salvate");
    }),
    button("Preluare automată a tichetelor de masă", async () => {
      if (!await ask("Tichetele de masă se iau din statul precedent și le înlocuiesc pe cele introduse deja în acest stat. Continuați?")) return;
      const count = await book("POST", `/payrolls/${payroll.id}/ticket-copy`, {});
      await done();
      say(`Tichete preluate pentru ${count} salariați`);
    })]), cancel(slot)));
  const nameOf = (id) => { const l = lines.find((x) => x.employee === id); return `${l.name} ${l.first_name}`; };
  slot.replaceChildren(el("h2", {}, `Tichete / Avantaje: ${line.name} ${line.first_name}`),
    el("div", { class: "bar" }, who, button("Tipărire...", some((rows) => {
      const mine = rows.filter((t) => t.employee === line.employee);
      return mine.length ? printTickets(root, payroll, mine, { lines, people }) : say("Salariatul nu are tichete sau avantaje salvate", true);
    })), button("Tipărire integrală...", some((rows) => printTickets(root, payroll, rows, { lines, people }))),
    button("Listă", some((rows) => {
      // A grid, so it exports to Excel.
      const named = rows.map((t) => ({ ...t, name: nameOf(t.employee), what: ticketName(t), value: ticketValue(t).toFixed(2) }));
      return preview(root, "Lista tichetelor și avantajelor", payroll, () => [grid([text("Salariat", "name"), text("Tip", "what"), text("Explicație", "note"), { title: "Număr", num: true, show: (r) => r.count, sort: (r) => r.count },
        sumColumn("Valoare unitară", "unit"), sumColumn("Total", "value", named)], named, { total: named })]);
    }))),
    el("details", {}, el("summary", {}, "Cum se impozitează"), el("p", { class: "note" }, "La tichetele de masă și de vacanță se rețin CASS și impozit, la cele cadou și CAS, la cele de creșă și culturale numai impozit. La avantajele în natură se datorează toate contribuțiile. Mobilitatea, sportul, turismul, hrana, cazarea, educația timpurie (cel mult 1.500 lei pe copil) și alte avantaje de la art. 76 alin. (4^1) nu se impozitează, împreună, până la 33% din salariul de bază; ce depășește este avantaj."),
      el("p", { class: "note" }, "Cadourile, inclusiv tichetele cadou, date cu una dintre ocaziile de la art. 76 alin. (4) lit. a) nu se impozitează până la 300 lei de persoană și ocazie: la Număr scrieți câte persoane au primit (salariatul și copiii minori). Restul și cadourile fără ocazie se impozitează ca un avantaj. Ajutoarele de deces, boală gravă, naștere, dispozitive medicale sau calamități și transportul la serviciu nu se impozitează. Acestea sunt numai declarate în D112; cheltuiala se înregistrează cu documentul de plată."),
      el("p", { class: "note" }, "O sumă scrisă în Detalii înlocuiește tichetele de aici.")),
    form);
}

// ---------------------------------------------------------------- Printed documents

const signerRoles = ["Administrator", "Director economic", "Întocmit"];

/**
 * One document of a payroll, alone on the screen. `build(lines)` makes its content; it can be
 * split by work point or activity and limited to chosen employees. `by` is the first grouping,
 * `blank` offers the document without its values and `back` is where it returns.
 */
export async function preview(root, title, payroll, build, { lines = [], people = [], split = true, by: first = "", blank = false, back = () => open("payroll") } = {}) {
  const options = await book("GET", "/payroll-options");
  root.layout = null;
  const heading = el("input", { value: title, "aria-label": "Titlul documentului", class: "doc-title" });
  const chosen = new Set(lines.map((l) => l.employee));
  const paper = el("div", { class: "printout" });
  const personOf = (id) => people.find((p) => p.employee === id);
  const signers = signerRoles.map((role) => field(role, role, options.signers[role] ?? ""));
  const signatures = () => el("p", { class: "signatures" }, signerRoles.filter((r, i) => r !== "Director economic" || signers[i].querySelector("input").value)
    .map((r) => `${r}: ${signers[signerRoles.indexOf(r)].querySelector("input").value || "____________"}`).join("      "));
  const by = choice("Grupare", "by", [["", "Fără grupare"], ["work_point", "Pe puncte de lucru"], ["activity", "Pe activități / centre de profit"]], first);
  const empty = blank ? check("Foi goale, de completat de mână", "blank", false) : null;
  const filled = () => ({ blank: Boolean(empty?.querySelector("input").checked) });
  const draw = () => {
    const kept = lines.filter((l) => chosen.has(l.employee));
    const key = by.querySelector("select").value;
    const groupsOf = (l) => {
      const p = personOf(l.employee);
      if (key === "work_point") return [p?.work_point || "Fără punct de lucru"];
      return p?.activities.length ? p.activities : ["Fără activitate"];
    };
    const groups = key ? [...new Set(kept.flatMap(groupsOf))].sort() : [""];
    const { name, tax_code: code, trade_register: register } = app.firm;
    paper.replaceChildren(el("p", {}, [name, code && `c.f. ${code}`, register && `r.c. ${register}`].filter(Boolean).join(", ")),
      ...groups.map((g) => el("section", { class: key ? "group" : "" }, g ? el("h2", {}, g) : null,
      ...build(g ? kept.filter((l) => groupsOf(l).includes(g)) : kept, filled()), signatures())));
  };
  by.addEventListener("change", draw);
  empty?.addEventListener("change", draw);
  for (const node of signers) node.addEventListener("change", guarded(async () => {
    draw();
    await book("PUT", "/payroll-options", { ...options, signers: Object.fromEntries(signerRoles.map((r, i) => [r, signers[i].querySelector("input").value.trim()])) });
  }));
  const select = () => el("details", {}, el("summary", {}, "Tipărire selectivă"), ...lines.map((l) => {
    const node = check(`${l.code} ${l.name} ${l.first_name}`, `pick_${l.employee}`, true);
    node.querySelector("input").addEventListener("change", (e) => {
      if (e.target.checked) chosen.add(l.employee); else chosen.delete(l.employee);
      draw();
    });
    return node;
  }));
  // Drawn first, so that a table of the document gets the common export buttons.
  draw();
  show(root, `${app.firm.name}: ${monthTitle(payroll.month)}`,
    el("div", { class: "bar" }, main("_Tipărire", () => print()), button("_Înapoi", back)),
    heading, split && lines.length ? el("div", { class: "bar" }, by, empty, select()) : null,
    el("div", { class: "bar" }, ...signers), paper);
}

/** The statements of permanent bonuses and of retentions, detailed or summed by name. */
export async function statement(root, payroll, kind, summary) {
  const [{ lines, people }, { parts, withheld }, defined] = await Promise.all([book("GET", `/payrolls/${payroll.id}`), book("GET", `/payrolls/${payroll.id}/parts`),
    kind === "retention" ? book("GET", "/retentions") : []]);
  // A retention that takes nothing this month is left out, as the reference program does.
  const rows = kind === "bonus" ? parts.filter((p) => p.kind === "bonus").map((p) => ({ ...p, value: p.amount }))
    : withheld.map((w) => ({ ...w, value: [w.from_pay, w.from_base, w.from_gross].find((v) => cents(v)) })).filter((w) => w.value);
  if (!rows.length) return say(kind === "bonus" ? "Statul nu are sporuri permanente" : "Statul nu are rețineri", true);
  const what = kind === "bonus" ? "sporuri permanente" : "rețineri";
  const title = summary ? `Centralizator ${what}` : `Situația de ${what}`;
  await preview(root, title, payroll, (kept) => {
    const ids = new Set(kept.map((l) => l.employee));
    const mine = rows.filter((r) => ids.has(r.employee));
    if (summary) {
      const names = [...new Set(mine.map((r) => r.name))].sort();
      return [sheet(["Denumire", "Salariați", "Suma"], [...names.map((n) => {
        const of = mine.filter((r) => r.name === n);
        return [n, of.length, money(total(of, "value"))];
      }), ["TOTAL", "", money(total(mine, "value"))]])];
    }
    const nameOf = (id) => { const l = kept.find((x) => x.employee === id); return `${l.code} ${l.name} ${l.first_name}`; };
    // The percentage of a retention without a fixed sum.
    const percentOf = (r) => blankable(defined.find((d) => d.employee === r.employee && d.name === r.name && !cents(d.amount))?.percent);
    if (kind === "bonus") {
      // The total of a person stands on their last bonus.
      const last = (r) => mine.filter((x) => x.employee === r.employee).at(-1) === r;
      return [sheet(["Salariat", "Denumire spor", "Procent", "Baza calcul", "Valoare spor", "Total"], [...mine.map((r) => [nameOf(r.employee), r.name, r.percent === null ? "" : short(r.percent), r.base === null ? "" : money(r.base),
        money(r.value), last(r) ? money(total(mine.filter((x) => x.employee === r.employee), "value")) : ""]), ["TOTAL", "", "", "", money(total(mine, "value")), money(total(mine, "value"))]]),
      mine.some((r) => r.base === null && r.percent !== null) ? el("p", { class: "note" }, "Baza lipsește la statele calculate înainte ca programul să o păstreze.") : ""];
    }
    return [sheet(["Salariat", "Reținere", "Procent", "Cont", "Suma"], [...mine.map((r) => [nameOf(r.employee), r.name, percentOf(r), r.account, money(r.value)]), ["TOTAL", "", "", "", money(total(mine, "value"))]])];
  }, { lines, people });
}

/** The payslip of one person by e-mail: through the server, else as a draft. */
export const mailButton = (payroll, employee) => button("Trimite pe e-mail ✉", async () => ((await mailState()).smtp ? sendPayslip(payroll, employee) : download(`/payrolls/${payroll}/lines/${employee}/mail`, {})), { class: "bar" });

// ---------------------------------------------------------------- Payroll setup

/** The pairs of accounts that validation books, as the settings give them now. */
export function journalTemplate(accounts) {
  const rows = [["expense", "salaries", "Total venit brut plătit în bani", "Cheltuieli cu salariile"], ["salaries", "tax", "Impozit reținut", "Impozit - salarii"],
    ["salaries", "cas", "CAS 25% reținut", "CAS individuală - salariați"], ["salaries", "cass", "CASS 10% reținut", "CASS individuală - salariați"],
    ["salaries", "advances", "Avans plătit", "Avans - salariați"], ["salaries", "retentions", "Rețineri (sau contul reținerii)", "Rețineri - salariați"],
    ["sick_fund", "sick_payable", "Concedii medicale din fonduri (FNUASS, FAAMBP)", "Concedii medicale suportate din FNUASS"], ["sick_payable", "salaries", "Aceeași sumă", "Indemnizații de concediu medical"],
    ["tax", "redirected", "Impozit redirecționat (art. 123^1)", "Redirecționare impozit"], ["cas_difference", "cas", "Diferența de CAS suportată de angajator", "Diferență CAS"],
    ["voucher_expense", "vouchers", "Tichete de masă și de vacanță", "Tichete de masă / Vacanță"], ["benefit_expense", "benefit", "Alte tichete", "Alte tichete"],
    ["benefit_expense", "salaries", "Avantaje în natură", "Avantaje în natură"], ["salaries", "in_kind", "Aceeași sumă", "Avantaje în natură acordate"],
    ["cass_difference", "cass", "Diferența de CASS suportată de angajator", "Diferență CASS"], ["cam_expense", "cam", "CAM 2,25%", "CAM"],
    ["cas_employer_expense", "cas_employer", "CAS 4% sau 8%, condiții deosebite sau speciale", "CAS - angajator"],
    ["other_expense", "other_payable", "Venit brut: colaboratori, administratori, alte categorii", "Ch. - alte categorii asimilate salariilor"],
    ["other_payable", "other_tax", "Impozitul lor", "Impozit - alte categorii asim. salariilor"], ["other_payable", "cas", "CAS a lor", "CAS individuală - alte categorii asim. salariilor"],
    ["other_payable", "cass", "CASS a lor", "CASS individuală - alte categorii asim. salariilor"], ["cam_other_expense", "cam_other", "CAM 2,25% pentru ei", "CAM - alte categorii"]];
  return grid([text("Debit", "debit"), text("Credit", "credit"), text("Suma preluată", "source"), text("Explicație", "note")],
    rows.map(([debit, credit, source, note]) => ({ debit: accounts[debit], credit: accounts[credit], source, note })), {});
}

/** Hours of the timesheet, average wage, deductions. */
export async function setupExtras(reload) {
  const [options, wages, table] = await Promise.all([book("GET", "/payroll-options"), book("GET", "/average-wages"), book("GET", `/deduction-table${query({ month: month() })}`)]);
  const hours = el("form", { class: "form" }, field("Oră început activitate", "start_hour", options.start_hour, { type: "time" }), field("Oră sfârșit activitate", "end_hour", options.end_hour, { type: "time" }),
    check("Transmite diurna impozabilă în stat ca sumă netă", "per_diem_net", options.per_diem_net));
  hours.append(el("div", { class: "bar" }, main("Salvez programul", async () => {
    await book("PUT", "/payroll-options", { ...options, ...values(hours) });
    await reload();
    say("Salvat");
  })));
  const average = el("form", { class: "form" }, field("De la luna", "month", "", { type: "month", required: true }), field("Salariu mediu brut", "amount", "", { inputmode: "decimal", required: true }), field("Actul normativ", "source", "", { required: true }));
  average.append(el("div", { class: "bar" }, button("Adaug salariu mediu", async () => {
    await book("PUT", "/average-wages", wageOf(average, "salariul mediu brut"));
    await reload();
  })));
  const personal = el("details", {}, el("summary", {}, `Deducerile personale (art. 77), salariu minim ${money(table.minimum)} lei, ${money(table.hour)} lei/oră`),
    el("p", { class: "note" }, "Valorile sunt cele din lege și nu se modifică. La acestea se adaugă 15% din salariul minim sub 26 de ani și 100 lei pentru fiecare copil înscris la școală."),
    grid([sumColumn("Venit brut până la", "gross"), ...["0", "1", "2", "3", "4+"].map((n, i) => ({ title: `${n} persoane`, num: true, show: (r) => money(r.deductions[i]) }))], table.rows, {}));
  return [el("h2", {}, "Programul de lucru pentru pontaj și diurnă"), hours,
    el("h2", {}, "Salariul mediu brut"), el("p", { class: "note" }, "Plafonează indemnizația pentru părinți (L. 19/2020) și șomajul tehnic OUG 30/2020."),
    grid([{ title: "De la luna", show: (w) => monthTitle(w.month), sort: (w) => w.month }, sumColumn("Salariu mediu", "amount"), text("Actul normativ", "source")], wages, {}), average,
    el("h2", {}, "Deducerea personală"), personal];
}

/** The month as a calendar: a click on a day changes it between free and worked. */
export function calendar(days, reload) {
  const shown = field("Luna", "month", app.calendarMonth ?? month(), { type: "month" });
  const box = el("div");
  const worked = el("p", {});
  const draw = () => {
    const chosen = values(shown).month;
    app.calendarMonth = chosen;
    const [y, m] = chosen.split("-").map(Number);
    const first = (new Date(y, m - 1, 1).getDay() + 6) % 7;
    const cells = [...Array(first).fill(null), ...Array.from({ length: new Date(y, m, 0).getDate() }, (_, i) => i + 1)];
    const weeks = Array.from({ length: Math.ceil(cells.length / 7) }, (_, w) => cells.slice(w * 7, w * 7 + 7));
    const isFree = (d, at) => days.find((h) => h.date === `${chosen}-${String(d).padStart(2, "0")}`)?.free ?? at >= 5;
    worked.textContent = `Nr. zile lucrătoare: ${cells.filter((d, at) => d && !isFree(d, at % 7)).length}`;
    box.replaceChildren(el("table", { class: "calendar" }, el("thead", {}, el("tr", {}, ...["Lu", "Ma", "Mi", "Jo", "Vi", "Sâ", "Du"].map((d) => el("th", {}, d)))),
      el("tbody", {}, ...weeks.map((week) => el("tr", {}, ...week.map((d, i) => {
        if (!d) return el("td", {});
        const day = `${chosen}-${String(d).padStart(2, "0")}`;
        const holiday = days.find((h) => h.date === day);
        const free = holiday ? holiday.free : i >= 5;
        return el("td", { class: free ? "free" : "" }, button(String(d), async () => {
          if (i >= 5) return say("Sâmbăta și duminica sunt oricum libere", true);
          if (!await ask(`${roDate(day)}: ${free ? "devine zi lucrătoare" : "devine zi liberă"}?`)) return;
          await book("PUT", "/holidays", { date: day, name: holiday?.name ?? "", free: !free });
          await reload();
        }, { title: holiday?.name ?? "", "aria-label": `Ziua ${roDate(day)}${free ? ", liberă" : ""}` }));
      }))))));
  };
  shown.addEventListener("change", draw);
  draw();
  return el("div", {}, el("div", { class: "bar" }, shown), box, worked);
}

/** The percentages of sick leave: those of the law and those the user set. */
export async function sickPercents(reload) {
  const [codes, own] = await Promise.all([book("GET", `/sick-codes${query({ date: `${month()}-01` })}`), book("GET", "/sick-percents")]);
  const form = el("form", { class: "form" }, choice("Cod", "code", codes.filter((c) => !["R", "T"].includes(c.percent)).map((c) => [c.code, `${c.code} ${c.name}`]), "01"),
    field("De la data", "since", `${month()}-01`, { type: "date", required: true }), field("Procent (0 șterge)", "percent", "", { inputmode: "numeric" }));
  form.append(el("div", { class: "bar" }, main("Salvez procentul", async () => {
    const v = values(form);
    await book("PUT", "/sick-percents", { code: v.code, since: v.since, percent: Number(v.percent || 0) });
    await reload();
    say("Salvat");
  })));
  const lawful = (p) => ({ R: "diferența, cel mult 25%", T: "diferența, cel mult 25%" }[p] ?? `${p}%`);
  return [el("h2", {}, "Procentele concediilor medicale"), el("p", { class: "note" }, "Procentele din lege la data de azi. Un procent propriu le înlocuiește de la data lui, numai pentru această societate."),
    grid([text("Cod", "code"), text("Denumire", "name"), { title: "Procent din lege", show: (c) => (["02", "03", "04"].includes(c.code) ? `${lawful(c.percent)}; confirmat (FAAMBP) 80%` : lawful(c.percent)) }], codes, {}),
    ...(own.length ? [grid([text("Cod", "code"), date("De la", "since"), { title: "Procent propriu", num: true, show: (r) => r.percent }], own, {})] : []), form];
}

// ---------------------------------------------------------------- Import files

// An XLSX file is untrusted: the sizes that it declares are not believed, and one shared text
// can stand in many cells.
const XLSX_FILE = 5 * 1024 * 1024;
const XLSX_PART = 10_000_000;
const XLSX_TEXT = 20_000_000;
const XLSX_CELL = 4000;
const XLSX_ROWS = 20_001;
const tooLarge = () => new Error("Fișierul este prea mare");

/** The text of one part of the archive. Unpacking stops at the limit. */
async function unpacked(data, stored) {
  const reader = (stored ? data.stream() : data.stream().pipeThrough(new DecompressionStream("deflate-raw"))).getReader();
  const pieces = [];
  for (let size = 0; ;) {
    const { done, value } = await reader.read();
    if (done) return new Blob(pieces).text();
    size += value.length;
    if (size > XLSX_PART) {
      await reader.cancel();
      throw tooLarge();
    }
    pieces.push(value);
  }
}

/** The first sheet of an XLSX file as CSV text with `;`, read in the browser. */
export async function xlsxText(file) {
  if (file.size > XLSX_FILE) throw tooLarge();
  const bytes = new Uint8Array(await file.arrayBuffer());
  const view = new DataView(bytes.buffer);
  let end = bytes.length - 22;
  while (end >= 0 && view.getUint32(end, true) !== 0x06054b50) end -= 1;
  if (end < 0) throw new Error("Fișierul nu este XLSX");
  const entries = new Map();
  let at = view.getUint32(end + 16, true);
  for (let n = view.getUint16(end + 10, true); n > 0; n--) {
    const length = view.getUint16(at + 28, true);
    const name = new TextDecoder().decode(bytes.subarray(at + 46, at + 46 + length));
    entries.set(name, { method: view.getUint16(at + 10, true), size: view.getUint32(at + 20, true), offset: view.getUint32(at + 42, true) });
    at += 46 + length + view.getUint16(at + 30, true) + view.getUint16(at + 32, true);
  }
  const part = async (name) => {
    const entry = entries.get(name);
    if (!entry) return null;
    const start = entry.offset + 30 + view.getUint16(entry.offset + 26, true) + view.getUint16(entry.offset + 28, true);
    const data = new Blob([bytes.subarray(start, start + entry.size)]);
    return new DOMParser().parseFromString(await unpacked(data, entry.method === 0), "application/xml");
  };
  const shared = [...(await part("xl/sharedStrings.xml"))?.getElementsByTagName("si") ?? []].map((si) => [...si.getElementsByTagName("t")].map((t) => t.textContent).join(""));
  const first = await part("xl/worksheets/sheet1.xml");
  if (!first) throw new Error("Fișierul nu are o foaie de calcul");
  const found = first.getElementsByTagName("row");
  if (found.length > XLSX_ROWS) throw tooLarge();
  let held = 0;
  const kept = (text) => {
    const cell = text.slice(0, XLSX_CELL);
    held += cell.length;
    if (held > XLSX_TEXT) throw tooLarge();
    return cell;
  };
  const rows = [...found].map((row) => {
    const cells = [];
    for (const c of row.getElementsByTagName("c")) {
      const letters = /^[A-Z]+/.exec(c.getAttribute("r") ?? "")?.[0];
      const column = letters ? [...letters].reduce((n, l) => n * 26 + l.charCodeAt(0) - 64, 0) - 1 : cells.length;
      if (column > 100) continue;
      const value = c.getElementsByTagName("v")[0]?.textContent ?? "";
      const kind = c.getAttribute("t");
      cells[column] = kept(kind === "s" ? shared[Number(value)] ?? "" : kind === "inlineStr" ? [...c.getElementsByTagName("t")].map((t) => t.textContent).join("") : value);
    }
    return Array.from(cells, (v) => v ?? "");
  });
  const heads = (rows[0] ?? []).map((h) => h.trim().toLowerCase());
  return rows.map((row, i) => row.map((cell, column) => {
    // A date cell holds the days since 30.12.1899.
    const serial = i > 0 && heads[column]?.startsWith("data") && /^\d{5}$/.test(cell);
    const value = serial ? new Date(Date.UTC(1899, 11, 30) + Number(cell) * 86400000).toISOString().slice(0, 10) : cell;
    return /[;"\r\n]/.test(value) ? `"${value.replaceAll('"', '""')}"` : value;
  }).join(";")).join("\r\n");
}
