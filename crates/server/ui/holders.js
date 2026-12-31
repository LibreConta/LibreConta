// Shareholders with their dividends, and the management charts.
import { declaration } from "./beneficial.js";
import { docHead } from "./goods.js";
import { download, printSheet, table as sheetTable } from "./panel.js";
import { amount, app, ask, book, button, cents, check, choice, el, field, flag, grid, guarded, iso, leading, money, monthTitle, open, query, roDate, say, show, text, today, typed, until, values, newDate } from "./ui.js";

const holderFields = [["name", "Nume / Denumire"], ["first_name", "Prenume"], ["tax_code", "CNP / CUI"], ["share", "Dețineri %"], ["shares", "Număr de părți sociale"], ["dividend_account", "Cont dividende"], ["id_series", "CI serie și număr"], ["id_issuer", "Eliberat de"], ["county", "Județ"], ["city", "Localitate"], ["sector", "Sector"], ["street", "Strada"], ["street_number", "Nr."], ["block", "Bl."], ["staircase", "Sc."], ["floor", "Et."], ["apartment", "Ap."], ["postal_code", "Cod poștal"], ["country", "Țara domiciliu"], ["citizenship", "Cetățenie"], ["phone", "Telefon"], ["email", "Email"], ["iban", "IBAN"], ["notes", "Mențiuni"]];
const redraw = () => open("shareholders");
const declarationButtons = () => [["3a", "Declarație beneficiari reali - online"], ["3", "Declarație beneficiari reali - ghișeu"]].map(([number, label]) => button(label, async () => {
  app.declarationForm = number;
  app.holderTab = "declaration";
  await redraw();
}));

async function holders(content) {
  const rows = await book("GET", "/shareholders");
  const holder = el("div");
  let selected = null;
  const hints = { dividend_account: { placeholder: "ex. 457.001" }, share: { title: "Se scrie separat de numărul de părți sociale. Dividendele se împart după acest procent." },
    shares: { title: "Se scrie separat de „Dețineri %”. La beneficiarii reali contează numărul, când îl au toți asociații." } };
  const edit = (a) => {
    // What kind of holder it is stands first: it says how the name and the code are filled.
    const form = el("form", { class: "form" },
      leading(check("Persoană juridică", "legal_person", a.legal_person)),
      field("Cod", "code", a.code ?? "", { readonly: Boolean(a.id), placeholder: "automat" }),
      ...holderFields.map(([key, label]) => field(label, key, a[key] ?? "", { ...hints[key], required: key === "name" })),
      field("CI eliberată la data", "id_date", a.id_date ?? "", { type: "date" }),
      check("Administrator", "administrator", a.administrator));
    const company = form.querySelector("[name=legal_person]");
    // A company has no first name and no identity card. What was typed there stays.
    const kind = () => {
      for (const key of ["first_name", "id_series", "id_issuer", "id_date"]) form.querySelector(`[name=${key}]`).disabled = company.checked;
      // A person has a CNP, a company a fiscal code.
      form.querySelector("[name=tax_code]").placeholder = company.checked ? "ex. RO12345678" : "13 cifre";
    };
    company.addEventListener("change", kind);
    kind();
    form.append(el("div", { class: "bar" }, button("_Salvez", async () => {
      const v = values(form);
      const saved = await book(a.id ? "PUT" : "POST", a.id ? `/shareholders/${a.id}` : "/shareholders",
        { ...v, share: typed(v.share), shares: Number(v.shares || 0), dividend_account: v.dividend_account || null, id_date: v.id_date || null });
      let done = "Asociatul a fost salvat";
      if (await book("GET", `/shareholders/${saved.id}/supplier`)
        && await ask(`${saved.name} ${saved.first_name} nu este în lista de furnizori. Îl adaug cu contul ${saved.dividend_account} și tipul de impozit Dividende?`, true)) {
        const supplier = await book("POST", `/shareholders/${saved.id}/supplier`);
        done = `Asociatul a fost salvat și este furnizorul ${supplier.code}`;
      }
      await redraw();
      say(done);
    }, { class: "main" }), button("_Renunț", () => holder.replaceChildren())));
    // A Romanian natural person is not saved without the CNP.
    const needs = () => {
      const v = values(form);
      form.querySelector("[name=tax_code]").required = !v.legal_person && ["", "RO"].includes(v.country.toUpperCase());
    };
    form.addEventListener("change", needs);
    needs();
    holder.replaceChildren(form);
    // A new holder starts with what kind it is.
    form.querySelector(a.id ? "[name=name]" : "[name=legal_person]").focus();
  };
  const table = grid([text("Cod", "code"), text("Nume", "name"), text("Prenume", "first_name"), flag("Administrator", "administrator"), { title: "Dețineri %", num: true, show: (a) => a.share }, text("Cont dividende", "dividend_account"), text("CI - Serie + Nr.", "id_series"), text("CI - Eliberat de", "id_issuer"), { title: "CI - La data", key: "id_date", show: (a) => (a.id_date ? roDate(a.id_date) : "") }, text("CNP / CUI", "tax_code"), text("Județ", "county"), text("Localitate", "city")], rows, { remember: (a) => { selected = a; } });
  content.replaceChildren(el("div", { class: "bar" },
    button("_Adaug", () => edit({ country: "RO", citizenship: "România" })),
    button("_Modific", () => (selected ? edit(selected) : say("Selectați un asociat", true))),
    button("_Șterg", async () => {
      if (!selected || !await ask(`Ștergeți ${selected.name}?`)) return;
      await book("DELETE", `/shareholders/${selected.id}`);
      await redraw();
    }), ...declarationButtons()), holder, table);
}

async function owners(content) {
  const rows = await book("GET", "/beneficial-owners");
  const administrators = (await book("GET", "/shareholders")).filter((a) => a.administrator);
  const draft = el("textarea", { rows: 20, cols: 100, "aria-label": "Textul declarației", class: "wide" });
  const printed = el("pre", { class: "printout document" });
  draft.addEventListener("input", () => { printed.textContent = draft.value; });
  content.replaceChildren(
    el("p", { class: "note" }, "Persoanele fizice cu peste 25% sau care controlează firma altfel și reprezentanții legali. Formularele oficiale sunt în butoanele de declarație; textul de mai jos este un proiect."),
    el("div", { class: "bar" }, ...declarationButtons(), button("Declarația privind beneficiarii reali", async () => {
      const made = await book("GET", `/statements/paper${query({ paper: "owners", end: until() })}`);
      draft.value = printed.textContent = made.body;
    }), button("_Tipărire", () => print())), draft, printed,
    el("h2", {}, "Beneficiari reali"),
    grid([text("Nume", "name"), text("Prenume", "first_name"), text("CNP", "tax_code"), { title: "Dețineri %", num: true, show: (a) => a.share }, text("Cetățenie", "citizenship"), text("Țara domiciliu", "country"), text("Localitate", "city")], rows),
    el("h2", {}, "Reprezentanți legali"),
    grid([text("Nume", "name"), text("Prenume", "first_name"), text("CNP", "tax_code")], administrators));
}

const splitGrid = (lines) => grid([text("Asociat", "name"), amount("Dividend brut", (l) => l.gross), { title: "Cota %", num: true, show: (l) => l.rate }, amount("Impozit reținut", (l) => l.tax), amount("Dividend net", (l) => l.net)], lines);

async function dividends(content) {
  const rows = await book("GET", "/dividends");
  const companies = (await book("GET", "/shareholders")).filter((a) => a.legal_person);
  const preview = el("div");
  const form = el("form", { class: "form" },
    field("Nr. hotărârii", "number", "", { required: true }), field("Data hotărârii", "date", newDate(), { type: "date", required: true }),
    field("Profitul anului", "year", String(Number(newDate().slice(0, 4)) - 1), { inputmode: "numeric" }), field("Dividende brute (lei)", "total", "", { inputmode: "decimal" }),
    ...companies.map((a) => check(`${a.name}: scutit (art. 43 alin. (4) Cod fiscal)`, `exempt-${a.id}`)));
  const read = () => {
    const v = values(form);
    return { number: v.number, date: v.date, year: Number(v.year), total: typed(v.total), exempt: companies.filter((a) => v[`exempt-${a.id}`]).map((a) => a.id) };
  };
  form.append(el("div", { class: "bar" },
    button("Calculez", async () => preview.replaceChildren(splitGrid(await book("POST", "/dividends/split", read())))),
    button("_Validez", async () => {
      await book("POST", "/dividends", read());
      await redraw();
      say("Dividendele au fost repartizate: 117 = 457 și 457 = 446");
    }, { class: "main" })));
  content.replaceChildren(form, preview, ...rows.map((d) => el("section", {},
    el("h2", {}, `Hotărârea ${d.number} din ${roDate(d.date)}, profitul ${d.year}`),
    splitGrid(d.lines),
    el("p", { class: "note" }, `Impozitul se virează până la 25 a lunii următoare plății; pentru dividendele neplătite, până la ${roDate(d.tax_deadline)}.`),
    button("Șterg repartizarea", async () => {
      await book("DELETE", `/dividends/${d.id}`);
      await redraw();
    }))));
}

async function shareholders(root) {
  const tab = app.holderTab ?? "holders";
  const content = el("div");
  await { holders, dividends, owners, declaration }[tab](content);
  // The list opens alone, as in the reference program; its other pages have a way back.
  const pages = [["holders", "Lista"], ["dividends", "Dividende"], ["owners", "Beneficiari reali"]].filter(([key]) => tab !== "holders" || key !== "holders");
  show(root, "Acționari / Asociați", el("div", { class: "bar" }, ...pages.map(([key, label]) =>
    button(label, async () => { app.holderTab = key; await redraw(); }, tab === "holders" ? {} : { "aria-pressed": String(key === tab) }))), ...content.childNodes);
}

const metrics = [["profit", "Profit"], ["income", "Venituri"], ["expense", "Cheltuieli"], ["collections", "Încasări"], ["payments", "Plăți"]];
const svg = (tag, props, ...children) => {
  const node = document.createElementNS("http://www.w3.org/2000/svg", tag);
  for (const [key, value] of Object.entries(props)) node.setAttribute(key, value);
  node.append(...children);
  return node;
};

/** Bars from a zero line: gains go up, losses go down. */
function chart(points, key, daily) {
  const amounts = points.map((p) => cents(p[key]) / 100);
  const top = Math.max(0, ...amounts);
  const bottom = Math.min(0, ...amounts);
  const span = top - bottom || 1;
  const [width, height, pad] = [Math.max(560, points.length * (daily ? 30 : 90)), 220, 28];
  const y = (v) => pad + ((top - v) / span) * (height - pad - 46);
  const step = width / points.length;
  const label = (p) => (daily ? p.period.slice(8) : monthTitle(p.period));
  return el("div", { class: "chart" }, svg("svg", { viewBox: `0 0 ${width} ${height}`, width, height, role: "img", "aria-label": `Grafic ${metrics.find(([k]) => k === key)[1]}` },
    ...points.flatMap((p, i) => {
      const v = amounts[i];
      const bar = svg("rect", { x: i * step + step * 0.2, width: step * 0.6, y: Math.min(y(v), y(0)), height: Math.abs(y(v) - y(0)), class: v < 0 ? "loss" : "gain" }, svg("title", {}, `${label(p)}: ${money(p[key])}`));
      const value = svg("text", { x: i * step + step / 2, y: v < 0 ? y(v) + 14 : y(v) - 5, "text-anchor": "middle" }, v === 0 ? "" : money(p[key]));
      const name = svg("text", { x: i * step + step / 2, y: height - 6, "text-anchor": "middle", class: "axis" }, label(p));
      return daily ? [bar, name] : [bar, value, name];
    }),
    svg("line", { x1: 0, x2: width, y1: y(0), y2: y(0), class: "zero" })));
}

/** The points of one activity: each period as the report by activities shows it. */
async function ofActivity(series, activity, weight) {
  for (const point of series.points) {
    const [from, to] = series.daily ? [point.period, point.period]
      : [`${point.period}-01`, `${point.period}-${String(new Date(Number(point.period.slice(0, 4)), Number(point.period.slice(5)), 0).getDate()).padStart(2, "0")}`];
    const report = await book("GET", `/management/activities${query({ from, to, weight })}`);
    const row = report.rows.find((r) => r.code === activity.code);
    const total = (a, b) => ((cents(a ?? "0") + cents(b ?? "0")) / 100).toFixed(2);
    Object.assign(point, {
      income: total(row?.direct_income, row?.indirect_income), expense: total(row?.direct_expense, row?.indirect_expense), profit: row?.profit ?? "0.00",
      collections: "0.00", payments: "0.00",
    });
  }
  series.total = Object.fromEntries(["income", "expense", "profit", "collections", "payments"].map((key) => [key,
    (series.points.reduce((s, p) => s + cents(p[key]), 0) / 100).toFixed(2)]));
}

/** An amount of the chart's table: a loss is red there as in the chart. */
const signed = (title, key) => {
  const shown = (text, plain) => (cents(text) < 0 ? el("span", { class: "negative" }, money(text)) : plain);
  const column = amount(title, (p) => p[key], (t) => t[key]);
  return { ...column, show: (p) => shown(p[key], column.show(p)), total: (t) => shown(t[key], column.total(t)) };
};

const together = (a, b) => ((cents(a) + cents(b)) / 100).toFixed(2);

const nameOfAccount = (a) => app.accounts.find((x) => x.symbol === a.account)?.name ?? "";

/** The activities with their sums and, under them, the accounts of the chosen one. */
function activityTables(rows) {
  const split = el("div", { class: "pair" });
  const accounts = (row) => split.replaceChildren(...[["6", "Cheltuieli"], ["7", "Venituri"]].map(([class_, title]) => {
    const parts = row.accounts.filter((a) => a.account.startsWith(class_));
    return el("div", {}, el("h2", {}, `${title}: ${row.code} ${row.name}`),
      grid([text("Cont", "account"), { title: "Denumire", show: (a) => nameOfAccount(a), tip: (a) => nameOfAccount(a) },
        amount("Directe", (a) => a.direct), amount("Indirecte", (a) => a.indirect), amount("Total", (a) => together(a.direct, a.indirect))], parts, { aside: true }));
  }));
  const table = grid([text("Cod", "code"), text("Activitate", "name"),
    amount("Cheltuieli directe", (r) => r.direct_expense), amount("Cheltuieli indirecte", (r) => r.indirect_expense), amount("Total cheltuieli", (r) => together(r.direct_expense, r.indirect_expense)),
    amount("Venituri directe", (r) => r.direct_income), amount("Venituri indirecte", (r) => r.indirect_income), amount("Total venituri", (r) => together(r.direct_income, r.indirect_income)),
    amount("Profit", (r) => r.profit)], rows, { onselect: accounts, selected: (r) => r.code === "0000" });
  accounts(rows[0]);
  return [table, split];
}

/** `Tipărire cu elemente...`: each activity with the accounts that make its sums. */
function printElements(rows, span) {
  const sums = (title, direct, indirect) => ["", title, money(direct), money(indirect), money(together(direct, indirect))];
  printSheet(...docHead("Profit pe activități", "", "", [`Perioada ${roDate(span.from)} - ${roDate(span.to)}`]), ...rows.flatMap((row) => [
    el("h2", {}, `${row.code} ${row.name}`),
    sheetTable(["Cont", "Denumire", "Directe", "Indirecte", "Total"], [
      ...row.accounts.map((a) => [a.account, nameOfAccount(a), money(a.direct), money(a.indirect), money(together(a.direct, a.indirect))]),
      sums("Venituri", row.direct_income, row.indirect_income), sums("Cheltuieli", row.direct_expense, row.indirect_expense),
      ["", "Profit", "", "", money(row.profit)]])]));
}

const chartTitles = { profit: "Situația profitului", income: "Situația veniturilor", expense: "Situația cheltuielilor", collections: "Situația încasărilor", payments: "Situația plăților" };

/** The chart as a picture file: the colours of the screen are written into it. */
function saveChart(drawn) {
  const copy = drawn.cloneNode(true);
  const marks = [...drawn.querySelectorAll("rect, line, text")];
  copy.querySelectorAll("rect, line, text").forEach((mark, i) => {
    const { fill, stroke } = getComputedStyle(marks[i]);
    mark.setAttribute("fill", fill);
    mark.setAttribute("stroke", stroke);
  });
  copy.setAttribute("font-family", "system-ui, sans-serif");
  copy.setAttribute("font-size", "11");
  download("grafic.svg", new XMLSerializer().serializeToString(copy));
}

async function dashboards(root) {
  // The whole year, whatever the working interval, as the reference program does.
  app.dash ||= { from: `${newDate().slice(0, 4)}-01-01`, to: `${newDate().slice(0, 4)}-12-31`, metric: "profit", tab: "chart", weight: "income" };
  const s = app.dash;
  const content = el("div");
  const range = query({ from: s.from, to: s.to });
  const activities = s.tab === "chart" ? await book("GET", "/groups/activities") : [];
  if (s.tab === "chart") {
    const series = await book("GET", `/management${range}`);
    const chosen = activities.find((a) => String(a.id) === s.activity);
    if (chosen) await ofActivity(series, chosen, s.weight);
    const picture = chart(series.points, s.metric, series.daily);
    const figures = grid([{ title: series.daily ? "Ziua" : "Luna", show: (p) => (series.daily ? roDate(p.period) : monthTitle(p.period)), sort: (p) => p.period }, ...metrics.map(([key, label]) => signed(label, key))], series.points, { total: series.total });
    // A year stands whole; the days of a month or more years scroll.
    if (series.points.length <= 12) figures.classList.add("whole");
    const title = field("Titlu grafic", "title", s.title || chartTitles[s.metric]);
    content.append(el("div", { class: "bar" }, title,
      button("_Tipărire", () => printSheet(...docHead(s.title || chartTitles[s.metric], "", "", [`Perioada ${roDate(s.from)} - ${roDate(s.to)}`]), picture.cloneNode(true), figures.cloneNode(true))),
      button("Salvare grafic", () => saveChart(picture.querySelector("svg")))), picture, figures);
    title.addEventListener("change", (event) => { s.title = event.target.value.trim(); });
  } else {
    const report = await book("GET", `/management/activities${query({ from: s.from, to: s.to, weight: s.weight })}`);
    content.append(
      report.unshared ? el("p", { class: "note" }, "Nicio activitate nu are venituri sau cheltuieli directe, deci sumele indirecte nu se pot repartiza.") : "",
      el("p", { class: "note" }, `Total venituri ${money(report.total_income)}, total cheltuieli ${money(report.total_expense)}.`),
      el("div", { class: "bar" }, button("Tipărire cu elemente...", () => printElements([...report.rows, report.all], s))),
      ...activityTables([report.all, ...report.rows]));
  }
  // Money is not followed by activity.
  const chosenMetrics = () => (s.activity ? metrics.slice(0, 3) : metrics);
  if (s.activity && !chosenMetrics().some(([key]) => key === s.metric)) s.metric = "profit";
  const bar = el("div", { class: "bar" }, field("De la", "from", s.from, { type: "date" }), field("Până la", "to", s.to, { type: "date" }),
    s.tab === "chart" ? choice("Grafic", "metric", chosenMetrics(), s.metric) : choice("Repartizare cheltuieli indirecte", "weight", [["income", "După venituri directe"], ["expense", "După cheltuieli directe"], ["none", "Fără repartizare"]], s.weight),
    ...(activities.length ? [choice("Activitate", "activity", [["", "Toate activitățile"], ...activities.map((a) => [String(a.id), `${a.code} ${a.name}`])], s.activity ?? "")] : []));
  bar.addEventListener("change", guarded(async (event) => {
    s[event.target.name] = event.target.value;
    // Another chart has its own title.
    if (event.target.name === "metric") s.title = "";
    await open("dashboards");
  }));
  show(root, "Situații manageriale", bar, el("div", { class: "bar" }, ...[["chart", "Grafice"], ["activities", "Profit pe activități"]].map(([key, label]) =>
    button(label, async () => { s.tab = key; await open("dashboards"); }, { "aria-pressed": String(key === s.tab) }))), content);
}

export const holderScreens = { shareholders, dashboards };
