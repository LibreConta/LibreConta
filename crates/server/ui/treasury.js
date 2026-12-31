// Cash register, bank journal and settlements, and the panel that distributes a sum on documents.
import { partnerNotes } from "./hover.js";
import { panel as form_ } from "./panel.js";
import { cashButtons } from "./sales-tools.js";
import { app, ask, book, button, optionData, cents, choice, date, el, field, grid, guarded, idOrNull, ifAny, lookup, nameOf, iso, money, open, period, query, roDate, say, sayNotes, show, summed, text, today, typed, values, newDate, leading } from "./ui.js";

// The title and the automatic accounts that a register offers.
const registers = { cash: ["Registru de casă", ["cash"]], bank: ["Jurnal de bancă", ["bank_1", "bank_2", "bank_3"]], advances: ["Deconturi", ["advances_1", "advances_2", "advances_3"]] };
const fromCents = (value) => (value / 100).toFixed(2);

/** "Modific" and "Șterg" of a day: its lines move to another date, or all of them go. */
export function dayButtons(holder, account, day, reload) {
  return [
    button("_Modific", () => {
      const date_ = day();
      if (!date_) return say("Selectați o zi", true);
      form_(holder, null, [field("Data nouă", "to", date_, { type: "date", required: true })], async (v) => {
        await book("POST", "/treasury/day/move", { account, date: date_, to: v.to });
        app.day = v.to;
        await reload();
        say("Ziua a fost mutată");
      });
    }),
    button("Ște_rg", async () => {
      const date_ = day();
      if (!date_) return say("Selectați o zi", true);
      if (!await ask(`Ștergeți toate liniile din ${roDate(date_)}?`)) return;
      await book("POST", "/treasury/day/delete", { account, date: date_ });
      await reload();
    }),
  ];
}

/**
 * Documents with a field for what is settled of each. `available` is the sum to share, in bani;
 * without one, `made` is told the sum of what is ticked.
 */
export function settlePanel(documents, available, paying = documents[0]?.direction === "in", instrument = false, before = [], made = () => {}) {
  const summary = el("p", { class: "note" });
  const lines = () => rows.filter((r) => r.paid.value.trim()).map((r) => ({ document: r.d.id, amount: typed(r.paid.value) }));
  const total = () => {
    const settled = lines().reduce((s, l) => s + cents(l.amount), 0);
    // Without a typed sum the ticked invoices make it.
    const sum = available() || settled;
    if (!available()) made(settled);
    const [whole, part] = paying ? ["De plătit", "Plătit"] : ["De încasat", "Încasat"];
    const parts = instrument ? [[part, settled], [whole, sum]] : [[whole, sum], ["Suma stinsă", settled]];
    summary.textContent = [...parts, ["Suma rămasă", sum - settled]].map(([label, value]) => `${label}: ${money(fromCents(value))}`).join(" | ");
  };
  const rows = documents.map((d) => {
    const paid = el("input", { inputmode: "decimal", "aria-label": `Achitat ${d.number}`, value: before.find((s) => s.document.id === d.id)?.amount ?? "", oninput: total });
    const whole = el("input", { type: "checkbox", "aria-label": `Integral ${d.number}`, onchange: () => {
      paid.value = "";
      const left = available() - lines().reduce((s, l) => s + cents(l.amount), 0);
      const unpaid = cents(d.unpaid);
      if (whole.checked) paid.value = fromCents(unpaid > 0 && left > 0 ? Math.min(unpaid, left) : unpaid);
      total();
    } });
    return { d, paid, whole };
  });
  const head = ["Nr. factură", "Data", "Scadent", ...(instrument ? [] : ["Cont"]), "Total", "Neachitat", "Achitat", "Integral"];
  const first = (d) => [d.number, roDate(d.date), d.due ? roDate(d.due) : "", ...(instrument ? [] : [d.account])];
  /** The sum goes to the oldest invoices first. */
  const fifo = () => {
    let left = available();
    if (!left) return say("Completați întâi suma", true);
    for (const row of [...rows].sort((a, b) => a.d.date.localeCompare(b.d.date))) {
      const unpaid = cents(row.d.unpaid);
      const value = unpaid > 0 && left > 0 ? Math.min(unpaid, left) : 0;
      row.paid.value = value ? fromCents(value) : "";
      row.whole.checked = value > 0 && value === unpaid;
      left -= value;
    }
    total();
  };
  const table = el("table", {}, el("thead", {}, el("tr", {}, ...head.map((t) => el("th", {}, t)))),
    el("tbody", {}, ...rows.map(({ d, paid, whole }) => el("tr", {},
      ...[...first(d), money(d.total), money(d.unpaid), paid, whole].map((cell) => el("td", {}, cell))))));
  total();
  return { node: el("div", { class: "settle" }, el("div", { class: "grid" }, table), summary, el("div", { class: "bar" }, button("FIFO", fifo))), lines, total };
}

async function register(root, name) {
  const [title, keys] = registers[name];
  const mains = keys.map((key) => app.auto[key]).filter(Boolean);
  const all = app.accounts.filter((a) => mains.some((main) => a.symbol === main || a.symbol.startsWith(`${main}.`)));
  // Advances in currency have their own screen.
  const inCurrency = name === "advances" ? await book("GET", "/currency-advances") : [];
  const inLei = all.filter((a) => !inCurrency.includes(a.symbol));
  const accounts = inLei.length ? inLei : all;
  const account = accounts.some((a) => a.symbol === app.registers[name]) ? app.registers[name] : accounts[0].symbol;
  const data = await book("GET", `/treasury${query({ account, from: app.from, to: app.to })}`);
  const projects = await book("GET", "/groups/projects");
  const marked = new Map(projects.length ? await book("GET", `/entry-projects${query({ from: app.from, to: app.to })}`) : []);
  let day = data.days.some((d) => d.date === app.day) ? app.day : data.days.at(-1)?.date;
  // The line that a jump from elsewhere names, only for this first drawing.
  const jumped = app.line;
  delete app.line;
  let line = null;
  const holder = el("div");
  const lower = el("div");
  const reload = () => open(app.screen);

  const onLine = (work) => () => (line ? work(line) : say("Selectați o linie", true));
  // Both accounts of a new line are that of the register: which one is typed over.
  const sides = name === "advances" ? [] : [`Încasare: aici rămâne ${account}. Plată: scrieți aici contul debitor.`, `Încasare: scrieți aici contul creditor. Plată: aici rămâne ${account}.`];
  const showDay = () => {
    line = data.lines.find((l) => l.date === day && l.id === jumped) ?? null;
    lower.replaceChildren(el("h2", { class: "sr" }, day ? `Operațiuni din ${roDate(day)}` : "Nicio operațiune în interval"),
      el("div", { class: "bar" },
        button("Adaug linie", () => editor(), { "data-key": "l" }),
        button("Modific linia", onLine((l) => editor(l))),
        button("Șterg linia", onLine(async (l) => {
          const also = l.source === "payment" ? " Documentele stinse de ea redevin neachitate." : "";
          if (!(await ask(`Ștergeți linia ${l.document} în sumă de ${money(l.amount)}?${also}`))) return;
          await book("DELETE", `/treasury/lines/${l.id}`);
          await reload();
        }))),
      grid([text("Nr. doc.", "document"), text("Cont debit", "debit"), text("Cont credit", "credit"), summed("Suma", (l) => l.amount),
        { ...summed("TVA Î/P", (l) => l.vat), hint: "TVA din încasarea (Î) sau din plata (P) de pe linie" }, text("Explicație", "explanation"),
        ...ifAny(projects, () => ({ title: "Proiect", show: (l) => nameOf(projects, marked.get(l.id)) }))], data.lines.filter((l) => l.date === day), { selected: (l) => l === line, remember: (l) => { line = l; } }));
    sides.forEach((hint, at) => { lower.querySelectorAll("th")[at + 1].title = hint; });
  };

  const editor = async (old = null) => {
    const before = old ? await book("GET", `/treasury/lines/${old.id}`) : { partner: null, settled: [] };
    const form = el("form", { class: "form" });
    const input = (n) => form.querySelector(`[name=${n}]`);
    const slot = el("div", { class: "wide" });
    let panel = null;
    let partners = [];
    let kind = null;
    let note = () => "";
    const partnerField = el("label", {}, "Terț", el("select", { name: "partner" }));
    partnerField.hidden = true;
    const other = () => (input("debit").value.trim() === account ? "credit" : "debit");
    const settlement = async () => {
      panel = null;
      slot.replaceChildren();
      const partner = partners.find((p) => p.id === Number(input("partner").value));
      partnerField.querySelector("select").title = note(partner?.id);
      if (!partner) return;
      input(other()).value = partner.account;
      const direction = kind === "suppliers" ? "in" : "out";
      // Paying a supplier or collecting from a customer settles; the reverse is a refund.
      const sign = (other() === "credit") === (direction === "out") ? 1 : -1;
      const mine = partner.id === before.partner ? before.settled : [];
      const others = (await book("GET", `/open-documents${query({ direction, partner: partner.id })}`)).filter((d) => !mine.some((s) => s.document.id === d.id));
      // A sum that the ticks made follows them; a typed one is shared among them.
      const made = (settled) => {
        const sum = input("amount");
        if (sum.value.trim() && !sum.dataset.made) return;
        sum.value = settled ? fromCents(Math.abs(settled)) : "";
        sum.dataset.made = settled ? "1" : "";
      };
      const available = () => (input("amount").dataset.made ? 0 : sign * cents(typed(input("amount").value)));
      panel = settlePanel([...mine.map((s) => s.document), ...others], available, undefined, false, mine, made);
      slot.replaceChildren(el("h2", {}, "Detalii"), panel.node);
    };
    const accountsChanged = async (changed) => {
      const value = input(changed).value.trim();
      const opposite = changed === "debit" ? "credit" : "debit";
      if (value && value !== account) input(opposite).value = account;
      const symbol = input(other()).value.trim();
      const wanted = symbol.startsWith(app.auto.suppliers) ? "suppliers" : symbol.startsWith(app.auto.customers) ? "customers" : null;
      const changedKind = wanted !== kind;
      if (changedKind) {
        kind = wanted;
        partners = wanted ? await book("GET", `/${wanted}`) : [];
        note = wanted ? await partnerNotes(wanted) : () => "";
        partnerField.hidden = !wanted;
        partnerField.querySelector("select").replaceChildren(el("option", { value: "" }, ""),
          ...partners.map((p) => el("option", { value: p.id, ...optionData(p) }, `${p.code} ${p.name}`)));
      }
      // The account of a partner names it, as in the reference program.
      const found = partners.find((p) => p.account === symbol);
      const chosen = found && Number(input("partner").value) !== found.id;
      if (chosen) input("partner").value = String(found.id);
      if (chosen || changedKind) await settlement();
      if (chosen) sayNotes(input("partner"));
    };
    form.append(
      leading(field("Data", "date", old?.date ?? (day && day >= app.from ? day : newDate()), { type: "date", required: true })),
      field("Nr. doc.", "number", old?.document ?? ""),
      // A new line has the account of the register on both sides, as in the reference program; one is typed over.
      field("Cont debit", "debit", old?.debit ?? account, { list: "account-list", title: sides[0], onchange: () => accountsChanged("debit") }),
      field("Cont credit", "credit", old?.credit ?? account, { list: "account-list", title: sides[1], onchange: () => accountsChanged("credit") }),
      field("Suma", "amount", old?.amount ?? "", { inputmode: "decimal", oninput: () => { delete input("amount").dataset.made; panel?.total(); } }),
      partnerField,
      field("Explicație", "explanation", old?.explanation ?? ""),
      ...ifAny(projects, () => lookup("Proiect", "project", projects, old ? marked.get(old.id) ?? null : null)),
      slot,
      el("div", { class: "bar" }, button("_Salvez", async () => {
        const v = values(form);
        const settle = panel?.lines() ?? [];
        const sum = fromCents(Math.abs(settle.reduce((s, l) => s + cents(l.amount), 0)));
        await book(old ? "PUT" : "POST", `/treasury/lines${old ? `/${old.id}` : ""}`, {
          account, date: v.date, number: v.number, debit: v.debit, credit: v.credit,
          amount: v.amount || !settle.length ? typed(v.amount) : sum,
          explanation: v.explanation, partner: idOrNull(v.partner), settle, project: idOrNull(v.project ?? ""),
        });
        app.day = v.date;
        await reload();
        say("Linia a fost salvată");
      }, { class: "main" }), button("_Renunț", () => holder.replaceChildren())));
    partnerField.addEventListener("change", settlement);
    if (old) {
      await accountsChanged(other());
      const found = partners.find((p) => p.id === before.partner) ?? partners.find((p) => p.account === input(other()).value.trim());
      if (found) { input("partner").value = String(found.id); await settlement(); }
    }
    // Both sides start with the account of the advance: the hint says which one to change.
    if (app.screen === "advances") {
      for (const name of ["debit", "credit"]) input(name).title = `Încasare (avans dat persoanei): debit ${account}, scrieți contul creditor. Plată (cheltuială sau rest restituit): credit ${account}, scrieți contul debitor`;
    }
    holder.replaceChildren(form);
    input("number").focus();
    waitFor(form);
    return form;
  };
  /** While a line is typed, what works with the day or prints waits for it. */
  const waitFor = (form) => requestAnimationFrame(() => {
    const off = [...root.querySelectorAll(":scope > .strip .records button, :scope > .foot .operations button")].filter((node) => !node.disabled && !node.matches(".standin"));
    for (const node of off) node.disabled = true;
    const watch = new MutationObserver(() => {
      if (holder.contains(form)) return;
      watch.disconnect();
      for (const node of off) node.disabled = false;
    });
    watch.observe(holder, { childList: true });
  });

  const money_ = (label, key) => summed(label, (d) => d[key]);
  const hinted = (hint, column) => ({ ...column, hint });
  // A day that starts or ends below zero shows that balance in red.
  const balance = (label, key) => ({ ...money_(label, key), show: (d) => (cents(d[key]) < 0 ? el("span", { class: "below" }, money(d[key])) : money(d[key])) });
  const upper = grid([date("Data", "date"), balance("Sold inițial zi", "opening"), money_("Încasări", "receipts"), money_("Plăți", "payments"),
    balance("Sold final zi", "closing"), hinted("Î: din încasări", money_("Bază TVA Î", "base_in")), hinted("Î: TVA din încasări", money_("TVA Î", "vat_in")), hinted("P: din plăți", money_("Bază TVA P", "base_out")), hinted("P: TVA din plăți", money_("TVA P", "vat_out"))],
    data.days, { selected: (d) => d.date === day, onselect: (d) => { day = app.day = d.date; showDay(); } });
  showDay();
  const accountChoice = choice("Cont contabil", "account", accounts.map((a) => [a.symbol, a.symbol]), account);
  const select = accountChoice.querySelector("select");
  select.disabled = accounts.length === 1;
  select.addEventListener("change", guarded(() => { app.registers[name] = select.value; return reload(); }));
  // A day comes with its first line, so the date is asked first.
  const addDay = async () => {
    const form = await editor();
    const date_ = form.querySelector(".date") ?? form.querySelector("[name=date]");
    date_.focus();
    date_.select?.();
  };
  show(root, title,
    period(reload),
    el("div", { class: "bar" }, button("_Adaug", addDay), ...dayButtons(holder, account, () => day, reload)),
    cashButtons(holder, { name, account, data, day: () => day, line: () => line, reload }),
    holder,
    el("div", { class: "sided" }, el("div", { class: "account" }, accountChoice, el("strong", {}, accounts.find((a) => a.symbol === account)?.name ?? "")), upper),
    lower);
  if (line) lower.querySelector(".grid").model.sight();
}

export const treasury = {
  cash: (root) => register(root, "cash"),
  bank: (root) => register(root, "bank"),
  advances: (root) => register(root, "advances"),
};
