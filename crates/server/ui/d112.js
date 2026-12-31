// The typed data of declaration 112: exemptions from the minimum base and co-insured persons.
import { book, button, choice, el, field, say, values } from "./ui.js";

const motives = [["", "automat"], ["1", "1 Elev sau student sub 26 de ani"], ["2", "2 Ucenic sub 18 ani"], ["3", "3 Persoană cu dizabilități sau cu drept la mai puțin de 8 ore"], ["4", "4 Pensionar pentru limită de vârstă"], ["5", "5 Mai multe contracte, cumulat cel puțin salariul minim"]];

export const motiveFields = (employees) => employees.filter((e) => e.daily_hours < 8)
  .map((e) => [`motive:${e.id}`, `Exceptare de la baza minimă: ${e.name} ${e.first_name}`, motives]);

/** The code of the hard or special conditions, for those who work in them. */
export const conditionFields = (employees, codes) => employees.filter((e) => e.conditions !== "normal")
  .map((e) => [`conditions:${e.id}`, `Indicativ condiții de muncă: ${e.name} ${e.first_name}`, codes.filter(([code]) => !code || [11, 19].includes(code) === (e.conditions === "hard"))
    .map(([code, name]) => [code ? String(code) : "", code ? `${code} ${name}` : e.conditions === "hard" ? "fără indicativ" : "(alegeți)"])
    .sort(([a], [b]) => a - b)]);

/** Where the free per diem of an employee is declared. */
export const detachedFields = (employees) => employees.map((e) => [`detached:${e.id}`, `Diurnă de detașare (nu delegare): ${e.name} ${e.first_name}`, "check"]);

/** A husband, wife or parent insured through the employee; at most three each. */
export function coinsuredForm(employees, saved, reload) {
  const rows = el("div");
  const chosen = choice("Salariat", "employee", [["", ""], ...employees.map((e) => [String(e.id), `${e.name} ${e.first_name}`])], "");
  const form = el("form", { class: "form" }, chosen, rows);
  const show = () => {
    const id = values(form).employee;
    const typed = (saved[`coinsured:${id}`] ?? "").split("|").map((p) => p.split(";"));
    rows.replaceChildren(...(id ? [0, 1, 2].map((n) => {
      const [kind = "", cnp = "", name = "", first = ""] = typed[n] ?? [];
      return el("div", { class: "bar" },
        choice(`Tip ${n + 1}`, `kind${n}`, [["", ""], ["S", "soț / soție"], ["P", "părinte"]], kind),
        field(`CNP ${n + 1}`, `cnp${n}`, cnp, { maxlength: "13" }), field(`Nume ${n + 1}`, `name${n}`, name), field(`Prenume ${n + 1}`, `first${n}`, first));
    }) : []));
  };
  chosen.addEventListener("change", show);
  form.append(el("div", { class: "bar" }, button("Salvez coasigurații", async () => {
    const v = values(form);
    if (!v.employee) return say("Alegeți salariatul", true);
    const text = [0, 1, 2].filter((n) => v[`cnp${n}`]?.trim())
      .map((n) => [v[`kind${n}`], v[`cnp${n}`], v[`name${n}`], v[`first${n}`]].map((x) => x.replace(/[;|]/g, " ").trim()).join(";")).join("|");
    await book("PUT", "/declarations/112/-", { [`coinsured:${v.employee}`]: text });
    await reload();
    say("Salvat");
  })));
  return form;
}
