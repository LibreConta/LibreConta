// `Simulări calcul salarii`: a free calculator of gross and net pay, in lei and in euro.
import { book, button, cents, check, choice, el, field, guarded, iso, money, open, query, say, short, show, today, typed, values } from "./ui.js";

const persons = [["", ""], ["0", "0"], ["1", "1"], ["2", "2"], ["3", "3"], ["4", "4+"]];
const sides = [["net", "Net"], ["gross", "Brut"]];
const parts = [["Contribuții salariat"], ["Sănătate (10%)", "cass"], ["CAS (25%)", "cas"], ["Deducere", "deduction"], ["Impozit (10%)", "tax"],
  ["Total contribuții salariat", "employee_total"], ["Contribuții societate"], ["Diferența CASS", "cass_difference"], ["Diferența CAS", "cas_difference"],
  ["CAM (2,25%)", "cam"], ["CAS angajator (4% sau 8%)", "cas_employer"], ["Total contribuții societate", "company_total"], ["Total general", "total"]];

/** `employees` can be chosen; without one nothing of the deduction comes from a record. */
export async function simulationWindow(root, month, employees, chosen) {
  const rate = await book("GET", `/rates/of${query({ currency: "EUR", date: iso(today) })}`).catch(() => null);
  const form = el("form", { class: "form" },
    choice("Salariat", "employee", [["", "calcul liber"], ...employees.map((e) => [String(e.id), `${e.code} ${e.name} ${e.first_name}`])], chosen ? String(chosen.id) : ""),
    field("Luna", "month", month, { type: "month" }),
    field("Cursul valutar utilizat", "rate", rate ? short(rate.rate, 4) : "", { inputmode: "decimal" }),
    check("Cu deducere personală", "deduction", true),
    choice("Nr. persoane întreținute", "persons", persons, ""));
  const input = (label, name) => el("input", { "aria-label": label, name, inputmode: "decimal", size: 10, autocomplete: "off" });
  const inputs = Object.fromEntries(sides.flatMap(([key, label]) => [[`${key}-lei`, input(`${label} lei`, `${key}-lei`)], [`${key}-eur`, input(`${label} euro`, `${key}-eur`)]]));
  const shown = {};
  const cell = (label, key, unit) => (shown[`${key}-${unit}`] = el("td", { class: "num", "aria-label": `${label} ${unit === "eur" ? "euro" : "lei"}` }));
  const table = el("table", { class: "simulation" },
    el("thead", {}, el("tr", {}, ...["", "Lei", "EUR"].map((h) => el("th", {}, h)))),
    el("tbody", {}, ...sides.map(([key, label]) => el("tr", {}, el("th", {}, label), el("td", {}, inputs[`${key}-lei`]), el("td", {}, inputs[`${key}-eur`]))),
      ...parts.map(([label, key]) => (key ? el("tr", {}, el("th", {}, label), cell(label, key, "lei"), cell(label, key, "eur")) : el("tr", {}, el("th", { colspan: 3 }, label))))));
  const terms = el("p", {});
  const note = el("p", { class: "note" });

  // The field last typed in is the one the others follow.
  let source = "gross-lei";
  let asked = 0;
  let waiting;
  const perEuro = () => Number(typed(form.querySelector("[name=rate]").value || "0"));
  const euro = (lei) => (perEuro() > 0 ? money((cents(lei) / 100 / perEuro()).toFixed(2)) : "");
  const clear = () => {
    for (const [name, node] of Object.entries(inputs)) if (name !== source) node.value = "";
    for (const node of Object.values(shown)) node.textContent = "";
    note.textContent = "";
  };
  const compute = async () => {
    const turn = ++asked;
    const v = values(form);
    const free = !v.employee;
    for (const name of ["deduction", "persons"]) form.querySelector(`[name=${name}]`).disabled = !free;
    const [side, unit] = source.split("-");
    const given = inputs[source].value.trim();
    if (!given) return clear();
    if (unit === "eur" && !(perEuro() > 0)) return say("Completați cursul valutar", true);
    // Salaries are whole lei.
    const lei = unit === "lei" ? typed(given) : `${Math.round(Number(typed(given)) * perEuro())}.00`;
    const pay = await book("POST", "/payroll-simulation", { month: v.month, employee: free ? null : Number(v.employee),
      deduction: v.deduction, persons: v.persons === "" ? null : Number(v.persons), [side]: lei });
    if (turn !== asked) return;
    for (const [key] of sides) {
      if (source !== `${key}-lei`) inputs[`${key}-lei`].value = pay[key];
      if (source !== `${key}-eur`) inputs[`${key}-eur`].value = perEuro() > 0 ? (cents(pay[key]) / 100 / perEuro()).toFixed(2) : "";
    }
    // A free calculator has no norm, so nothing is owed up to a minimum base.
    const differences = free ? { cas_difference: "0.00", cass_difference: "0.00" } : {};
    for (const [, key] of parts.filter((p) => p[1])) {
      const value = pay[key] ?? differences[key];
      shown[`${key}-lei`].textContent = value === undefined ? "-" : money(value);
      shown[`${key}-eur`].textContent = value === undefined ? "-" : euro(value);
    }
    note.textContent = [side === "net" && cents(pay.net) !== cents(lei) ? `Cel mai mic brut care dă cel puțin netul cerut; netul lui este ${money(pay.net)} lei.` : "",
      free ? "" : "Deducerea este cea din fișa salariatului. Diferențele de contribuții se calculează în statul de salarii."].join(" ").trim();
    terms.textContent = `Luna ${v.month}, curs ${v.rate || "-"}${free ? `, deducere personală: ${v.deduction && v.persons !== "" ? `da, persoane în întreținere: ${v.persons === "4" ? "4+" : v.persons}` : "nu"}` : `, salariat: ${form.querySelector("[name=employee]").selectedOptions[0].textContent}`}.`;
  };
  const later = () => { clearTimeout(waiting); asked += 1; waiting = setTimeout(guarded(compute), 250); };
  for (const [name, node] of Object.entries(inputs)) node.addEventListener("input", () => { source = name; later(); });
  form.addEventListener("input", later);
  form.addEventListener("submit", (event) => event.preventDefault());
  if (chosen) inputs["gross-lei"].value = short(chosen.salary);

  show(root, "Simulare calcul salariu",
    el("div", { class: "bar" }, button("Tipărire", () => print()), button("Închide", () => open("employees"))),
    form, terms, el("div", { class: "printout" }, table), note);
  await compute();
  inputs["gross-lei"].focus();
}
