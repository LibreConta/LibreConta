// What a payroll line can pay beside the salary: the types of hours, the other rights and the
// permanent bonuses. Their lists in `Configurare salarii`, their tables on a line, and the
// bonuses of one employee.
import { ask, book, button, cents, check, choice, el, field, flag, grid, guarded, idOrNull, money, roDate, say, short, text, typed, values } from "./ui.js";

const lei = (value) => (value ? typed(value) : "0.00");
const blankable = (value) => (value && cents(value) ? short(value) : "");
const due = [["cas", "CAS"], ["cass", "CASS"], ["tax", "Impozit"], ["cam", "CAM"]];
const hourBases = [["1", "Salariu bază + sporuri perm."], ["0", "Salariu bază"]];
/** The three predefined types of hours: the field of the hours and those of the percentage. */
const fixedHours = [["overtime_1", "overtime_1_percent"], ["overtime_2", "overtime_2_percent"], ["night_hours", "night_percent"]];
const percentKeys = ["overtime_1", "overtime_2", "night"];

/** A list with add, change and delete, whose records are kept in more than one place. */
function list({ title, note, columns, rows, blank, fields, save, remove, reload }) {
  let selected = null;
  const holder = el("div");
  const edit = (row) => {
    const form = el("form", { class: "form" }, ...fields(row));
    form.append(el("div", { class: "bar" }, button("_Salvez", async () => {
      await save(values(form), row);
      await reload();
      say("Salvat");
    }, { class: "main" }), button("_Renunț", () => holder.replaceChildren())));
    holder.replaceChildren(form);
    form.querySelector("input, select").focus();
  };
  const chosen = (work) => () => (selected ? work(selected) : say("Selectați o linie", true));
  return el("section", { class: "kinds" }, el("h2", {}, title), note ? el("p", { class: "note" }, note) : null,
    el("div", { class: "bar" }, button("Adaug", () => edit(blank())), button("Modific", chosen(edit)), button("Șterg", chosen(async (row) => {
      if (!(await remove(row))) return;
      await reload();
    }))), holder, grid(columns, rows, { remember: (r) => { selected = r; } }));
}

const percentColumn = (title = "Procent") => ({ title, num: true, show: (r) => blankable(r.percent), sort: (r) => Number(r.percent ?? 0) });
const lockNote = "Un tip blocat nu mai este propus în state, dar rămâne unde a fost folosit.";
/** A predefined type stays in the list, because payrolls name it by its place. */
const lockInstead = (row) => ask(`„${row.name}” este un tip predefinit și nu se șterge. Îl blocați, ca să nu mai fie propus în state?`);
const really = (row) => ask(`Ștergeți „${row.name}”?`);

/** `Ore suplimentare sau de noapte`. `store` writes a change of the settings. */
export function hourKinds(settings, own, store, reload) {
  const rows = [...settings.kinds.hours.map((k, i) => ({ fixed: i, name: k.name, percent: settings[percentKeys[i]], on: settings.bases ? settings.bases[i] : settings.on_bonuses, at_night: i === 2, blocked: k.blocked })),
    ...own.map((k) => ({ ...k, on: k.on_bonuses ?? settings.on_bonuses }))];
  const change = (i, changed) => ({
    [percentKeys[i]]: changed.percent, bases: rows.slice(0, 3).map((r, at) => (at === i ? changed.on : r.on)),
    kinds: { ...settings.kinds, hours: settings.kinds.hours.map((k, at) => (at === i ? { ...k, name: changed.name, blocked: changed.blocked } : k)) },
  });
  return list({
    title: "Ore suplimentare sau de noapte", rows, reload,
    note: `La orele suplimentare procentul este toată plata orei: 175 înseamnă ora și sporul de 75% (art. 123 Codul muncii). La orele de noapte este sporul care se adaugă la plata orei (art. 126). ${lockNote}`,
    columns: [text("Denumire", "name"), percentColumn(), { title: "Aplicat la", show: (r) => hourBases[r.on ? 0 : 1][1] }, flag("De noapte", "at_night"), flag("Blocat", "blocked")],
    blank: () => ({ name: "", percent: null, on: true, at_night: false, blocked: false }),
    fields: (r) => [field("Denumire", "name", r.name, { required: true }), field(r.fixed === undefined ? "Procent din valoarea orei (gol: numai sumă)" : "Procent din valoarea orei", "percent", r.percent ? short(r.percent) : "", { inputmode: "decimal" }),
      choice("Aplicat la", "on", hourBases, r.on ? "1" : "0"), check("De noapte", "at_night", r.at_night, { disabled: r.fixed !== undefined }), check("Blocat", "blocked", r.blocked)],
    async save(v, r) {
      const on = v.on === "1";
      if (r.fixed !== undefined) return store(change(r.fixed, { name: v.name, percent: lei(v.percent), on, blocked: v.blocked }));
      await book(r.id ? "PUT" : "POST", r.id ? `/hour-kinds/${r.id}` : "/hour-kinds", { name: v.name, percent: v.percent ? typed(v.percent) : null, on_bonuses: on, at_night: v.at_night, blocked: v.blocked });
    },
    async remove(r) {
      if (r.fixed === undefined) return (await really(r)) && (await book("DELETE", `/hour-kinds/${r.id}`), true);
      return (await lockInstead(r)) && (await store(change(r.fixed, { ...r, blocked: true })), true);
    },
  });
}

/** `Prime, depășiri de plan, alte drepturi`, each with what is due on it. */
export function rightKinds(settings, own, store, reload) {
  const rows = [...settings.kinds.items.map((k, i) => ({ fixed: i, ...k, ...settings.items[i] })), ...own];
  const change = (i, changed) => ({
    items: settings.items.map((rule, at) => (at === i ? Object.fromEntries(due.map(([k]) => [k, changed[k]])) : rule)),
    kinds: { ...settings.kinds, items: settings.kinds.items.map((k, at) => (at === i ? { name: changed.name, percent: changed.percent, blocked: changed.blocked } : k)) },
  });
  return list({
    title: "Prime, depășiri de plan, alte drepturi", rows, reload,
    note: `Procentul, din salariul pentru timpul lucrat, este numai propus pe linia din stat. ${lockNote}`,
    columns: [text("Denumire", "name"), percentColumn(), ...due.map(([k, label]) => flag(label, k)), flag("Blocat", "blocked")],
    blank: () => ({ name: "", percent: "0.00", cas: true, cass: true, tax: true, cam: true, blocked: false }),
    fields: (r) => [field("Denumire", "name", r.name, { required: true }), field("Procent", "percent", blankable(r.percent), { inputmode: "decimal" }), ...due.map(([k, label]) => check(`Se datorează ${label}`, k, r[k])), check("Blocat", "blocked", r.blocked)],
    async save(v, r) {
      const body = { ...v, percent: lei(v.percent) };
      if (r.fixed !== undefined) return store(change(r.fixed, body));
      await book(r.id ? "PUT" : "POST", r.id ? `/award-kinds/${r.id}` : "/award-kinds", body);
    },
    async remove(r) {
      if (r.fixed === undefined) return (await really(r)) && (await book("DELETE", `/award-kinds/${r.id}`), true);
      return (await lockInstead(r)) && (await store(change(r.fixed, { ...r, blocked: true })), true);
    },
  });
}

/** `Sporuri permanente`: name, default percentage, official type and what each stands on. */
export async function bonusKinds(reload) {
  const [bonuses, rules, types] = await Promise.all(["/bonuses", "/bonus-rules", "/bonus-types"].map((path) => book("GET", path)));
  const own = "Spor specific angajatorului";
  const typeOf = (id) => types.find(([key]) => key === id)?.[1] ?? own;
  // Without a rule a bonus stands on the salary for the time worked and counts for leave.
  const rows = bonuses.map((b) => ({ ...(rules.find((r) => r.bonus === b.id) ?? { amount: "0.00", on_worked: true, on_salary: false, bases: [], in_leave: true, mobility: false }), ...b }));
  return list({
    title: "Sporuri permanente", rows, reload,
    note: "Un spor stă pe salariul de bază sau pe salariul aferent timpului lucrat și, dacă bifați, pe alte sporuri. Tipul este cel din nomenclatorul REGES. Sporurile se atribuie din Salariați, unde pot avea și procent sau sumă fixă proprie.",
    columns: [{ title: "Cod", show: (r) => String(rows.indexOf(r) + 1).padStart(2, "0") }, text("Denumire spor", "name"), percentColumn("Procent implicit"), { title: "Tip spor", show: (r) => typeOf(r.kind) },
      flag("Aplicat la salariu de bază", "on_salary"), flag("Aplicat la salariu af. timp lucrat", "on_worked"), { title: "Și la sporurile", show: (r) => r.bases.map((id) => bonuses.find((b) => b.id === id)?.name).join(", ") },
      flag("CO", "in_leave"), { title: "Sumă fixă", num: true, show: (r) => (cents(r.amount) ? money(r.amount) : "") }, flag("Clauză de mobilitate", "mobility")],
    blank: () => ({ name: "", percent: "0.00", kind: "", amount: "0.00", on_worked: false, on_salary: true, bases: [], in_leave: true, mobility: false }),
    fields(r) {
      const ticks = [check("Salariu de bază", "on_salary", r.on_salary), check("Salariu aferent timpului lucrat", "on_worked", r.on_worked)];
      const boxes = ticks.map((t) => t.querySelector("input"));
      // Ticking one takes the other away.
      for (const box of boxes) box.addEventListener("change", () => { if (box.checked) for (const other of boxes) if (other !== box) other.checked = false; });
      return [field("Denumire spor", "name", r.name, { required: true }), field("Procent implicit", "percent", short(r.percent), { inputmode: "decimal" }), choice("Tip spor", "kind", [["", own], ...types], r.kind),
        field("Sumă fixă", "amount", blankable(r.amount), { inputmode: "decimal", title: "Goală: se aplică procentul" }),
        el("fieldset", {}, el("legend", {}, "Aplicat la"), ...ticks, ...bonuses.filter((b) => b.id !== r.id).map((b) => check(b.name, `base_${b.id}`, r.bases.includes(b.id)))),
        check("CO: se plătește și pentru concediul de odihnă", "in_leave", r.in_leave), check("Clauză de mobilitate (neimpozabilă, numai în registru)", "mobility", r.mobility)];
    },
    async save(v, r) {
      const saved = await book(r.id ? "PUT" : "POST", r.id ? `/bonuses/${r.id}` : "/bonuses", { name: v.name, percent: lei(v.percent), kind: v.kind });
      await book("PUT", "/bonus-rules", { bonus: saved.id, amount: lei(v.amount), on_worked: v.on_worked, on_salary: v.on_salary, in_leave: v.in_leave, mobility: v.mobility,
        bases: bonuses.filter((b) => v[`base_${b.id}`]).map((b) => b.id) });
    },
    remove: async (r) => (await really(r)) && (await book("DELETE", `/bonuses/${r.id}`), true),
  });
}

/** The permanent bonuses of one employee: percentage or fixed monthly amount, and the dates. */
export async function bonusWindow(slot, e) {
  const [bonuses, rules, all] = await Promise.all(["/bonuses", "/bonus-rules", "/employee-bonuses"].map((path) => book("GET", path)));
  if (!bonuses.length) return say("Definiți sporurile în Configurare salarii", true);
  const held = all.filter((a) => a.employee === e.id);
  const bonusOf = (id) => bonuses.find((b) => b.id === id);
  const amountOf = (a) => a.amount ?? rules.find((r) => r.bonus === a.bonus)?.amount ?? "0.00";
  const store = async (rows, message) => {
    await book("PUT", `/employees/${e.id}/bonuses`, rows);
    await bonusWindow(slot, e);
    say(message);
  };
  const title = el("h2", {}, `Sporuri permanente: ${e.name} ${e.first_name}`);
  let selected = null;
  const edit = (a) => {
    const free = bonuses.filter((b) => b.id === a.bonus || !held.some((h) => h.bonus === b.id));
    if (!free.length) return say("Salariatul are deja toate sporurile din listă", true);
    const percent = field("Procent", "percent", a.percent ? short(a.percent) : "", { inputmode: "decimal", oninput: () => { amount.querySelector("input").value = ""; } });
    const amount = field("Sumă fixă (lunară)", "amount", blankable(a.amount), { inputmode: "decimal", oninput: () => { percent.querySelector("input").value = ""; } });
    const pick = choice("Denumire spor permanent", "bonus", free.map((b) => [String(b.id), b.name]), String(a.bonus ?? free[0].id));
    const propose = () => { percent.querySelector("input").placeholder = short(bonusOf(Number(pick.querySelector("select").value)).percent); };
    pick.addEventListener("change", propose);
    propose();
    const form = el("form", { class: "form" }, pick, percent, amount, field("De la", "from", a.from ?? "", { type: "date" }), field("Până la", "to", a.to ?? "", { type: "date" }));
    form.append(el("div", { class: "bar" }, button("_Salvez", () => {
      const v = values(form);
      const row = { employee: e.id, bonus: idOrNull(v.bonus), from: v.from || null, to: v.to || null, percent: v.percent ? typed(v.percent) : null, amount: v.amount ? typed(v.amount) : null };
      return store([...held.filter((h) => h !== a), row], "Sporurile au fost salvate");
    }, { class: "main" }), button("_Renunț", () => bonusWindow(slot, e))));
    slot.replaceChildren(title, form);
    form.querySelector("select").focus();
  };
  const chosen = (work) => () => (selected ? work(selected) : say("Selectați un spor", true));
  slot.replaceChildren(title,
    el("div", { class: "bar" }, button("Adaug sporul", () => edit({})), button("Modific sporul", chosen(edit)), button("Șterg sporul", chosen(async (a) => {
      if (await ask(`Luați sporul „${bonusOf(a.bonus).name}” de la ${e.name} ${e.first_name}?`)) await store(held.filter((h) => h !== a), "Sporurile au fost salvate");
    }))),
    el("div", { class: "kinds" }, grid([{ title: "Denumire spor permanent", show: (a) => bonusOf(a.bonus).name }, { title: "Procent", num: true, show: (a) => (cents(amountOf(a)) ? "" : short(a.percent ?? bonusOf(a.bonus).percent)) },
      { title: "Sumă fixă (lunară)", num: true, show: (a) => (cents(amountOf(a)) ? money(amountOf(a)) : "") }, { title: "De la", show: (a) => (a.from ? roDate(a.from) : "") }, { title: "Până la", show: (a) => (a.to ? roDate(a.to) : "") }],
    held, { remember: (a) => { selected = a; } })));
}

// ---------------------------------------------------------------- One payroll line

const input = (label, value, more) => el("input", { "aria-label": label, value, inputmode: "decimal", size: 8, ...more });
const cells = (kind, ...inputs) => el("tr", {}, el("th", {}, kind), ...inputs.map((i) => el("td", {}, i)));
const table = (legend, heads, rows, note) => el("fieldset", { class: "wide" }, el("legend", {}, legend),
  el("table", { class: "wide" }, el("thead", {}, el("tr", {}, ...heads.map((h) => el("th", {}, h)))), el("tbody", {}, ...rows)), el("p", { class: "note wide" }, note));

/** `Tip, Ore, %, Suma` of one line: the predefined types, then those of the user. */
export async function hoursFields(payroll, line, settings) {
  const path = `/payrolls/${payroll}/lines/${line.employee}/hours`;
  const [kinds, saved] = await Promise.all([book("GET", "/hour-kinds"), book("GET", path)]);
  const offered = kinds.filter((k) => !k.blocked || saved.some((h) => h.kind === k.id));
  const fixed = fixedHours.map(([hours, percent], i) => ({ ...settings.kinds.hours[i], hours, percent, i })).filter((k) => !k.blocked || line.input[k.hours]);
  const rows = fixed.map(({ hours, percent, i, name }) => cells(name,
    input(name, line.input[hours] || "", { name: hours, inputmode: "numeric" }),
    input(`Procent ${name}`, line.input[percent] === null ? "" : short(line.input[percent]), { name: percent, placeholder: short(settings[percentKeys[i]]) }),
    el("output", { "aria-label": `Sumă ${name}` }, money(line.hour_pay[i]))));
  const own = offered.map((k) => {
    const old = saved.find((h) => h.kind === k.id);
    // A type without a percentage takes only a typed sum.
    const percent = k.percent === null ? null : old?.percent ?? k.percent;
    const row = cells(k.name, input(`Ore ${k.name}`, old?.hours || "", { "data-key-name": "hours", inputmode: "numeric" }),
      input(`Procent ${k.name}`, percent ? short(percent) : "", { "data-key-name": "percent", readonly: k.percent === null, title: k.percent === null ? "Tipul nu are procent. Scrieți suma" : "" }),
      input(`Sumă ${k.name}`, old ? blankable(old.amount) : "", { "data-key-name": "amount", readonly: Boolean(percent), title: "Sumă (fără procent)" }));
    row.dataset.hour = k.id;
    return row;
  });
  const node = table("Ore suplimentare și de noapte", ["Tip ore", "Ore", "%", "Suma"], [...rows, ...own],
    "Procentul gol este cel din configurare. La orele suplimentare este toată plata orei, la cele de noapte sporul adăugat.");
  return {
    node,
    /** Puts the predefined types in the line that is saved. */
    fill(body) {
      for (const { hours, percent } of fixed) {
        body[hours] = Number(node.querySelector(`[name=${hours}]`).value.trim() || 0);
        const given = node.querySelector(`[name=${percent}]`).value.trim();
        // As the reference program, a line keeps the percentage of the day its hours were typed.
        const preset = node.querySelector(`[name=${percent}]`).placeholder;
        body[percent] = given ? typed(given) : body[hours] ? typed(preset) : null;
      }
    },
    async save() {
      if (!own.length) return;
      const body = own.map((row) => {
        const read = Object.fromEntries([...row.querySelectorAll("input")].map((i) => [i.dataset.keyName, i.value.trim()]));
        return { kind: Number(row.dataset.hour), hours: Number(read.hours || 0), percent: read.percent ? typed(read.percent) : null, amount: lei(read.amount) };
      }).filter((h) => h.hours || cents(h.amount));
      await book("PUT", path, body);
    },
  };
}

/**
 * `Tip, Brut, %, Net` of one line. Any of the three gives the other two: the percentage is of
 * the salary for the time worked, and the net is what the right adds to the pay.
 */
export async function rightsFields(payroll, line, settings) {
  const at = `/payrolls/${payroll}/lines/${line.employee}`;
  const [kinds, saved] = await Promise.all([book("GET", "/award-kinds"), book("GET", `${at}/awards`)]);
  const rights = [...settings.kinds.items.map((k, i) => ({ ...k, item: i, amount: line.input.items[i] })),
    ...kinds.map((k) => ({ ...k, kind: k.id, amount: saved.find((a) => a.kind === k.id)?.amount ?? "0.00" }))].filter((r) => !r.blocked || cents(r.amount));
  const rows = rights.map((r) => {
    const gross = input(`Brut ${r.name}`, blankable(r.amount), r.kind ? {} : { name: `item_${r.item}` });
    const percent = input(`Procent ${r.name}`, blankable(r.percent)), net = input(`Net ${r.name}`, "");
    const compute = async (basis, given) => {
      const made = await book("POST", `${at}/item-value`, { ...(r.kind ? { kind: r.kind } : { item: r.item }), [basis]: lei(given) });
      gross.value = blankable(made.value);
      percent.value = made.percent === null ? "" : short(made.percent);
      net.value = blankable(made.net);
    };
    for (const [node, basis] of [[gross, "gross"], [percent, "percent"], [net, "net"]]) {
      node.addEventListener("change", guarded(() => compute(basis, node.value.trim())));
    }
    // The proposed percentage holds once it is confirmed.
    percent.addEventListener("keydown", (event) => { if (event.key === "Enter" && !gross.value && percent.value) guarded(() => compute("percent", percent.value.trim()))(event); });
    if (cents(r.amount)) queueMicrotask(guarded(() => compute("gross", short(r.amount))));
    return { ...r, gross, row: cells(r.name, gross, percent, net) };
  });
  return {
    node: table("Prime, depășiri de plan, alte drepturi", ["Tip drept", "Brut", "%", "Net"], rows.map((r) => r.row),
      "Scrieți brutul, procentul din salariul pentru timpul lucrat sau netul; celelalte două se calculează. Un procent propus în configurare se aplică cu Enter."),
    fill(body) {
      for (const r of rows) if (!r.kind) body.items[r.item] = lei(r.gross.value.trim());
    },
    async save() {
      if (!rows.some((r) => r.kind)) return;
      await book("PUT", `${at}/awards`, rows.filter((r) => r.kind && r.gross.value.trim()).map((r) => ({ kind: r.kind, amount: lei(r.gross.value.trim()) })));
    },
  };
}
