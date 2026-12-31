// `Pontaj`: the kept timesheet of a payroll, its rows and its print.
import { app, ask, book, button, cents, choice, digitsOnly, el, field, grid, guarded, monthTitle, open, say, short, show, values } from "./ui.js";
import { preview } from "./staff.js";

/** The first ten codes have a column of their own, as in the reference program. */
const COLUMNS = 10;
const weekdays = ["D", "L", "M", "M", "J", "V", "S"];
const hours = (value) => (value && Number(value) ? short(value) : "");
const nameOf = (r) => `${r.name} ${r.first_name}`.trim();

/** The columns of the totals: title, hint and value. */
function totalColumns(sheet, codes) {
  const used = codes.filter(([code], i) => i < COLUMNS || sheet.totals.codes[code]);
  return [["Lucrat", "Total ore lucrate", (t) => hours(t.worked)], ["Ore supl.", "Ore suplimentare", (t) => t.overtime || ""], ["Ore noapte", "Ore de noapte", (t) => t.night || ""],
    ["Sâmbătă", "Ore lucrate sâmbăta", (t) => hours(t.saturday)], ["Duminică", "Ore lucrate duminica", (t) => hours(t.sunday)], ["Nelucrat", "Total ore nelucrate", (t) => hours(t.missed)],
    ...used.map(([code, name]) => [code, name, (t) => hours(t.codes[code])])];
}

/** The sheet of one or more pages: two lines for a person, the days and their totals. */
function paper(sheet, codes, rows, blank) {
  const dates = sheet.free.map((_, i) => new Date(Number(sheet.month.slice(0, 4)), Number(sheet.month.slice(5)) - 1, i + 1));
  const cells = totalColumns(sheet, codes);
  const add = (pick) => rows.reduce((s, r) => s + cents(pick(r.totals) ?? "0"), 0);
  const total = (pick) => short((add(pick) / 100).toFixed(2));
  const listed = (t) => cells.map(([title, , read]) => [title, read(t)]).filter(([, v]) => v !== "").map(([title, v]) => `${title}: ${v}`).join("   ");
  const table = el("table", { class: "timesheet" },
    el("thead", {},
      el("tr", {}, el("th", { rowspan: 2 }, "Nr."), el("th", { rowspan: 2 }, "Numele și prenumele", el("br"), "Funcția"), el("th", { rowspan: 2 }, "Program"),
        ...dates.map((_, i) => el("th", { class: sheet.free[i] ? "off" : "" }, String(i + 1)))),
      el("tr", {}, ...dates.map((d, i) => el("th", { class: sheet.free[i] ? "off" : "" }, weekdays[d.getDay()])))),
    ...rows.map((r, n) => el("tbody", {},
      el("tr", {}, el("td", { rowspan: 2 }, String(n + 1)), el("td", { rowspan: 2 }, nameOf(r), el("br"), r.job), el("td", { rowspan: 2 }, r.start_hour, r.start_hour || r.end_hour ? " - " : "", r.end_hour),
        ...r.days.map((d, i) => el("td", { class: `day ${sheet.free[i] ? "off" : ""}` }, blank ? "" : d))),
      el("tr", {}, el("td", { class: "sums", colspan: dates.length }, blank ? "\u00a0" : listed(r.totals))))));
  const legend = codes.filter(([code], i) => i < COLUMNS || sheet.totals.codes[code]).map(([code, name]) => `${code} ${name}`).join(", ");
  return [table,
    blank ? null : el("p", { class: "grand" }, el("strong", {}, `Total ore lucrate: ${total((t) => t.worked)}`), `, din care sâmbăta ${total((t) => t.saturday)} și duminica ${total((t) => t.sunday)}. Ore suplimentare: ${rows.reduce((s, r) => s + r.totals.overtime, 0)}. Ore de noapte: ${rows.reduce((s, r) => s + r.totals.night, 0)}. `,
      el("strong", {}, `Total ore nelucrate: ${total((t) => t.missed)}`),
      ...codes.filter(([code]) => rows.some((r) => r.totals.codes[code])).map(([code]) => `, ${code} ${total((t) => t.codes[code])}`), "."),
    el("p", { class: "note" }, `Legenda: ${legend}. Un cod ține loc de orele normei; „5N” înseamnă 5 ore lucrate și restul normei nemotivat. P: prezent, cu norma pe lună.`)];
}

export async function timesheetScreen(root, payroll) {
  const path = `/payrolls/${payroll.id}/timesheet`;
  const { sheet, codes } = await book("GET", path);
  const again = () => timesheetScreen(root, payroll);
  root.layout = "timesheet";
  const holder = el("div", { class: "holder" });
  let current = sheet.rows.find((r) => r.id === app.sheetRow) ?? sheet.rows[0] ?? null;
  /** What the server would make is kept before a first change, so that a row can be named. */
  const keep = async () => {
    if (sheet.stored || !sheet.rows.length) return null;
    return (await book("POST", `${path}-refresh`, {})).rows;
  };

  const edit = async (row, at = 0) => {
    const kept = await keep();
    const record = kept && row.employee ? kept.find((r) => r.employee === row.employee) : row;
    const people = record.id ? [] : (await book("GET", "/employee-names")).filter((e) => !sheet.rows.some((r) => r.employee === e.id));
    const days = sheet.free.map((free, i) => el("label", { class: free ? "off" : "" }, String(i + 1),
      el("input", { "data-day": i, value: record.days[i] ?? "", size: 3, maxlength: 7, autocomplete: "off", "aria-label": `Ziua ${i + 1}` })));
    const form = el("form", { class: "form" },
      ...(record.id ? [] : [choice("Salariat", "employee", [["", "(altă persoană)"], ...people.map((e) => [String(e.id), `${e.code} ${e.name}`])], "")]),
      ...(record.employee ? [] : [field("Nume", "name", record.name, { required: true }), field("Prenume", "first_name", record.first_name)]),
      field("Funcția", "job", record.job), field("Punct de lucru", "work_point", record.work_point),
      field("Ora început", "start_hour", record.start_hour, { type: "time" }), field("Ora sfârșit", "end_hour", record.end_hour, { type: "time" }),
      field("Norma pe zi", "norm", record.norm, { inputmode: "numeric", oninput: digitsOnly }),
      el("fieldset", { class: "wide sheet-days" }, el("legend", {}, "Zilele: ore lucrate, un cod sau amândouă (8, CO, 5N)"), ...days),
      field("Ore suplimentare", "overtime", record.overtime || "", { inputmode: "numeric", oninput: digitsOnly }), field("Ore de noapte", "night", record.night || "", { inputmode: "numeric", oninput: digitsOnly }));
    form.append(el("div", { class: "bar" }, button("_Salvez", async () => {
      const v = values(form);
      const body = { ...record, ...v, employee: record.employee ?? (v.employee ? Number(v.employee) : null), norm: Number(v.norm || 0), overtime: Number(v.overtime || 0), night: Number(v.night || 0),
        days: days.map((d) => d.querySelector("input").value.trim()) };
      if (body.employee) body.name ||= "-";
      const saved = await book(record.id ? "PUT" : "POST", record.id ? `${path}/${record.id}` : path, { id: record.id, employee: body.employee, code: body.code ?? "", name: body.name, first_name: body.first_name ?? "",
        job: body.job, work_point: body.work_point, start_hour: body.start_hour, end_hour: body.end_hour, norm: body.norm, days: body.days, overtime: body.overtime, night: body.night });
      app.sheetRow = saved.id;
      await again();
      say("Linia a fost salvată");
    }, { class: "main" }), button("_Renunț", () => holder.replaceChildren())));
    // A person who is chosen from the employees brings the name.
    form.querySelector("[name=employee]")?.addEventListener("change", (e) => { form.querySelector("[name=name]").required = !e.target.value; });
    holder.replaceChildren(el("h2", {}, record.id ? `Pontaj: ${nameOf(record)}` : "Linie nouă în pontaj"), form);
    (days[at] ?? days[0]).querySelector("input").focus();
    days[at]?.querySelector("input").select();
  };
  const chosen = (work) => () => (current ? work(current) : say("Selectați o linie", true));
  const print = (by) => preview(root, "Foaie colectivă de prezență", payroll, (kept, { blank }) => {
    const ids = new Set(kept.map((l) => l.employee));
    return paper(sheet, codes, sheet.rows.filter((r) => ids.has(r.employee ?? `r${r.id}`)), blank);
  }, {
    // The sheet has its own work points, and rows of persons outside the payroll.
    lines: sheet.rows.map((r) => ({ employee: r.employee ?? `r${r.id}`, code: r.code, name: r.name, first_name: r.first_name })),
    people: sheet.rows.map((r) => ({ employee: r.employee ?? `r${r.id}`, work_point: r.work_point, activities: [] })),
    by, blank: true, back: again,
  });

  const day = (i) => ({ title: String(i + 1), class: sheet.free[i] ? "off day" : "day", show: (r) => el("span", { ondblclick: guarded(() => edit(r, i)) }, r.days[i] || "\u00a0"), sort: (r) => r.days[i] });
  const table = grid([{ title: "Cod", show: (r) => r.code }, { title: "Nume", show: (r) => r.name }, { title: "Prenume", show: (r) => r.first_name }, { title: "Punct de lucru", show: (r) => r.work_point },
    { title: "Funcția", show: (r) => r.job }, { title: "Ora început", show: (r) => r.start_hour }, { title: "Ora sfârșit", show: (r) => r.end_hour }, ...sheet.free.map((_, i) => day(i)),
    ...totalColumns(sheet, codes).map(([title, , read]) => ({ title, num: true, show: (r) => read(r.totals), sort: (r) => Number(read(r.totals) || 0), total: () => read(sheet.totals) }))],
  sheet.rows, { total: sheet.rows, selected: (r) => r.id === current?.id, remember: (r) => { current = r; app.sheetRow = r.id; }, rowClass: (r) => (r.typed ? "hand-typed" : "") });
  show(root, `Foaie colectivă de prezență, ${monthTitle(sheet.month)}`,
    el("div", { class: "bar" },
      button("_Adaug", () => edit({ days: sheet.free.map(() => ""), norm: 8 })),
      button("_Modific", chosen((r) => edit(r))),
      button("_Șterg", chosen(async (r) => {
        if (!(await ask(`Ștergeți ${nameOf(r)} din pontaj?`))) return;
        const kept = await keep();
        const row = kept ? kept.find((k) => k.employee === r.employee) : r;
        await book("DELETE", `${path}/${row.id}`);
        await again();
      })),
      button("Act_ualizare date", async () => {
        if (sheet.rows.some((r) => r.typed) && !(await ask("Foaia se face din nou din stat, iar ce ați scris în ea se pierde. Continuați?"))) return;
        await book("POST", `${path}-refresh`, {});
        await again();
        say("Pontajul a fost actualizat");
      }),
      button("_Tipărire...", () => print("")), button("Tipărire pe _puncte de lucru...", () => print("work_point")), button("În_apoi", () => open("payroll"))),
    ...sheet.notes.map((note) => el("p", { class: "note" }, note)),
    table, holder,
    el("p", { class: "note" }, "Dublu clic pe o zi pentru a o modifica. Modificările din pontaj nu schimbă statul de salarii."));
}
