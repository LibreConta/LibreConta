// "Memento" with its alerts, "Filiale", and the takeover buttons of the opening screen.
import { table as htmlTable } from "./panel.js";
import { app, ask, book, button, call, check, choice, choose, el, field, grid, idOrNull, iso, open, refresh, roDate, say, screens, show, text, today, values, flag } from "./ui.js";

const alertTable = (alerts, remember) => {
  if (!alerts.length) return el("p", { class: "note" }, "Nu există alerte pentru astăzi.");
  const table = grid([{ title: "Data", show: (a) => roDate(a.date), sort: (a) => a.date }, { title: "Zile rămase", num: true, show: (a) => a.days_left }, text("Explicație", "text")],
    alerts, { remember, rowClass: (a) => (a.days_left < 0 ? "direct" : "") });
  // Only the alert of an invoice has a button: without one, no row shows as chosen.
  if (!alerts.some((a) => a.document)) table.classList.add("unmarked");
  return table;
};

async function reminders(root) {
  const [rows, alerts, settings] = await Promise.all(["/reminders", "/alerts", "/alert-settings"].map((path) => book("GET", path)));
  let selected = null;
  let alerted = null;
  const holder = el("div");
  const edit = (r) => {
    const form = el("form", { class: "form" },
      field("Explicație", "text", r.text ?? ""),
      field("Termen", "due", r.due ?? iso(today), { type: "date", required: true }),
      field("Nr. zile avertizare", "warn_days", r.warn_days ?? 3, { inputmode: "numeric" }),
      check("Pregătit", "prepared", r.prepared),
      check("Rezolvat", "done", r.done));
    form.append(el("div", { class: "bar" }, button("_Salvez", async () => {
      const v = values(form);
      await book(r.id ? "PUT" : "POST", r.id ? `/reminders/${r.id}` : "/reminders", { ...v, warn_days: Number(v.warn_days || 0) });
      await open("reminders");
    }, { class: "main" }), button("_Renunț", () => holder.replaceChildren())));
    holder.replaceChildren(form);
    form.querySelector("[name=text]").focus();
  };
  const chosen = (work) => () => (selected ? work(selected) : say("Selectați o linie", true));
  // The permanent alerts, in the order and with the columns of the reference program. Every value can change.
  const cell = (label, value, props = {}) => el("input", { "aria-label": label, value, size: "3", inputmode: "numeric", ...props });
  const lines = settings.permanent.map((a) => ({
    a,
    text: el("input", { "aria-label": `Text ${a.key}`, value: a.text, size: "45" }),
    term: el("select", { "aria-label": `Tip termen ${a.key}` }, ...[["monthly", "Lunară"], ["quarterly", "Trimestrială"], ["yearly", "Anuală"]].map(([value, label]) => el("option", { value, selected: value === a.term }, label))),
    day: cell(`Termen în ziua ${a.key}`, a.day),
    month: cell(`Termen în luna ${a.key}`, a.month),
    warn_days: cell(`Nr. zile avertizare ${a.key}`, a.warn_days),
    active: el("input", { type: "checkbox", name: a.key, "aria-label": `Activă: ${a.text}`, checked: a.active }),
  }));
  const permanent = el("form", { class: "form" },
    el("div", { class: "wide" }, htmlTable(["Text", "Tip termen alertă", "Termen în ziua", "Termen în luna", "Nr. zile avertizare", "Activă"],
      lines.map((l) => [l.text, l.term, l.day, l.month, l.warn_days, l.active]))),
    check("Alertează-mă la scadența facturilor de ieșire", "sales_due", settings.sales_due),
    check("Alertează-mă la scadența facturilor de intrare", "purchases_due", settings.purchases_due));
  permanent.append(el("div", { class: "bar" }, button("Salvez alertele permanente", async () => {
    const v = values(permanent);
    await book("PUT", "/alert-settings", {
      permanent: lines.map((l) => ({ key: l.a.key, text: l.text.value, term: l.term.value, day: Number(l.day.value), month: Number(l.month.value), warn_days: Number(l.warn_days.value), active: l.active.checked })),
      sales_due: v.sales_due, purchases_due: v.purchases_due,
    });
    await open("reminders");
    say("Alertele au fost salvate");
  }, { class: "main" })));
  // The month counts only for a yearly term; elsewhere its box is grey.
  const yearly = (l) => { l.month.disabled = l.term.value !== "yearly"; };
  for (const l of lines) {
    yearly(l);
    l.term.addEventListener("change", () => yearly(l));
  }
  permanent.querySelectorAll("th")[3].title = "Luna din an, numai la termenul anual";
  const table = grid([text("Explicație", "text"), { title: "Termen", show: (r) => roDate(r.due), sort: (r) => r.due },
    { title: "Nr. zile avertizare", num: true, show: (r) => r.warn_days }, flag("Pregătit", "prepared"),
    flag("Rezolvat", "done")], rows, { remember: (r) => { selected = r; } });
  show(root, "Memento",
    el("h2", {}, "Alerte"), alertTable(alerts, (a) => { alerted = a; }),
    ...(alerts.some((a) => a.document) ? [el("div", { class: "bar" }, button("Rezolvat", async () => {
      if (!alerted?.document) return say("Selectați alerta unei facturi", true);
      await book("PUT", `/alerts/${alerted.document}/done`, {});
      await refresh();
      await open("reminders");
    }))] : []),
    el("h2", {}, "Termenele mele"),
    el("div", { class: "bar" },
      // They stand over the alerts too, so each says what it works on.
      button("_Adaug termen", () => edit({})),
      button("_Modific termenul", chosen(edit)),
      button("_Șterg termenul", chosen(async (r) => {
        if (!(await ask(`Ștergeți „${r.text}”?`))) return;
        await book("DELETE", `/reminders/${r.id}`);
        await open("reminders");
      }))),
    holder, table,
    el("h2", {}, "Alerte permanente"), permanent);
}

async function branches(root) {
  const rows = await book("GET", "/branches");
  let selected = null;
  const holder = el("div");
  const edit = (b) => {
    const form = el("form", { class: "form" }, field("Cod fiscal", "tax_code", b.tax_code ?? "", { inputmode: "numeric" }), field("Adresa", "address", b.address ?? ""));
    form.append(el("div", { class: "bar" }, button("_Salvez", async () => {
      await book(b.id ? "PUT" : "POST", b.id ? `/branches/${b.id}` : "/branches", values(form));
      await open("branches");
    }, { class: "main" }), button("_Renunț", () => holder.replaceChildren())));
    holder.replaceChildren(form);
    form.querySelector("input").focus();
  };
  const chosen = (work) => () => (selected ? work(selected) : say("Selectați o filială", true));
  show(root, "Filiale",
    el("div", { class: "bar" },
      button("_Adaug", () => edit({})),
      button("_Modific", chosen(edit)),
      button("_Șterg", chosen(async (b) => {
        if (!(await ask(`Ștergeți filiala ${b.tax_code}?`))) return;
        await book("DELETE", `/branches/${b.id}`);
        await open("branches");
      }))),
    holder, grid([text("Cod fiscal", "tax_code"), text("Adresa", "address")], rows, { remember: (b) => { selected = b; } }));
}

/** Under the list of employees, which office each one belongs to. */
async function employeeBranches(root) {
  const [employees, offices, assigned] = await Promise.all(["/employees", "/branches", "/employee-branches"].map((path) => book("GET", path)));
  const of = new Map(assigned);
  const form = el("form", { class: "form" },
    choice("Salariat", "employee", employees.map((e) => [String(e.id), `${e.code} ${e.name} ${e.first_name}`]), ""),
    choice("Cod fiscal filială", "branch", [["", "Sediul principal"], ...offices.map((b) => [String(b.id), b.tax_code])], ""));
  const input = (name) => form.querySelector(`[name=${name}]`);
  const current = () => { input("branch").value = String(of.get(Number(input("employee").value)) ?? ""); };
  form.addEventListener("change", (e) => { if (e.target.name === "employee") current(); });
  form.append(el("div", { class: "bar" }, button("Salvez filiala", async () => {
    const v = values(form);
    if (!v.employee) return;
    await book("PUT", `/employees/${v.employee}/branch`, { branch: idOrNull(v.branch) });
    await open("employees");
    say("Filiala a fost salvată");
  })));
  if (employees.length) current();
  const list = employees.filter((e) => of.has(e.id)).map((e) => ({ name: `${e.name} ${e.first_name}`, code: offices.find((b) => b.id === of.get(e.id))?.tax_code }));
  const parts = [el("h2", {}, "Filiala salariaților"), form, grid([text("Salariat", "name"), text("Cod fiscal filială", "code")], list)];
  // As the rest under the list: it is not of the record that is typed.
  for (const part of parts) part.classList.add("apart");
  root.append(...parts);
}

async function takeover(root) {
  const month = () => root.querySelector('[name="month"]').value;
  const holder = el("div");
  const bar = el("div", { class: "bar" },
    button("Solduri terți din facturi", async () => {
      const count = await book("POST", "/opening/partner-balances", { month: month() });
      await open("opening");
      say(`Au fost preluate soldurile a ${count} conturi analitice`);
    }, { disabled: Boolean(app.start), title: "Din facturile validate, datate înaintea lunii de începere" }),
    // The companies of this program, of which one is ticked "preluat" and transferred.
    button("Preluare automată", async () => {
      const firms = (await call("GET", "")).filter((f) => f.code !== app.firm.code && !f.blocked);
      const ticks = new Map(firms.map((f) => [f.code, el("input", { type: "checkbox", name: `taken-${f.code}`, "aria-label": `preluat ${f.code}`,
        onchange: (e) => { if (e.target.checked) for (const [code, box] of ticks) if (code !== f.code) box.checked = false; } })]));
      holder.replaceChildren(el("h2", {}, "Preluare din altă societate"),
        el("p", { class: "note" }, "Societatea curentă trebuie să fie nouă, fără date. Se preiau conturile analitice, soldurile, terții și facturile neachitate."),
        grid([{ title: "preluat", show: (f) => ticks.get(f.code) }, text("Cod", "code"), text("Denumirea societății", "name"), text("Cod fiscal", "tax_code")], firms),
        el("div", { class: "bar" },
          button("Transfer firma selectată", async () => {
            const code = firms.find((f) => ticks.get(f.code).checked)?.code;
            if (!code) return say("Bifați societatea din care preluați", true);
            await book("POST", "/opening/take-over", { source: code, month: month() });
            await choose(app.firm);
            await open("opening");
            say("Datele au fost preluate");
          }, { class: "main" }),
          button("_Renunț", () => holder.replaceChildren())));
    }, { disabled: Boolean(app.start) }));
  root.querySelector(".grid").before(bar, holder);
  if (!app.start) takeoverExtras(root, bar);
}

/** New analytic accounts in the list. */
function takeoverExtras(root, bar) {
  const holder = el("div");
  const analytic = () => {
    const form = el("form", { class: "form" }, field("Simbol (ex. 5121.1)", "symbol", "", { required: true }), field("Denumire", "name", "", { required: true }));
    form.append(el("div", { class: "bar" }, button("_Salvez", async () => {
      const v = values(form);
      const parent = app.accounts.filter((a) => v.symbol.startsWith(`${a.symbol}.`)).sort((a, b) => b.symbol.length - a.symbol.length)[0];
      if (!parent) return say("Simbolul trebuie să fie un analitic al unui cont existent, cu punct", true);
      await book("POST", "/accounts", { symbol: v.symbol, name: v.name, function: parent.function });
      await refresh();
      await open("opening");
    }, { class: "main" }), button("_Renunț", () => holder.replaceChildren())));
    holder.replaceChildren(form);
    form.querySelector("input").focus();
  };
  bar.append(button("Adaug analitic", analytic));
  bar.after(holder);
}

/** Alerts of the chosen company under the list of companies. */
async function companyAlerts(root) {
  if (!app.firm || app.firm.blocked || (!app.user.admin && app.user.kind === "agent")) return;
  const alerts = await book("GET", "/alerts");
  if (alerts.length) root.append(el("h2", {}, "Alerte", el("span", { class: "whose" }, `: ${app.firm.name}`)), alertTable(alerts));
}

export function extendOffice() {
  const extend = (name, more) => {
    const first = screens[name];
    screens[name] = async (root) => {
      await first(root);
      await more(root);
    };
  };
  extend("opening", takeover);
  extend("firms", companyAlerts);
  extend("employees", async (root) => { if (app.options.has_branches) await employeeBranches(root); });
}

export const officeScreens = { reminders, branches };
