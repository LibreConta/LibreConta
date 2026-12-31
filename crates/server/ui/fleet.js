// Vehicles with their documents and trip sheets, per diem and work norms.
import { panel } from "./common.js";
import { docHead, page, signatures } from "./goods.js";
import { rateOf } from "./online.js";
import { printSheet, raw, table as sheetTable } from "./panel.js";
import { periodOf, pick, spanOf } from "./report.js";
import { amount, app, ask, book, button, choice, date, el, field, grid, guarded, iso, lookup, money, open, period, query, quickSearch, roDate, say, short, show, text, today, typed, values, newDate, must } from "./ui.js";

const paperKinds = [["insurance", "Asigurare obligatorie"], ["casco", "CASCO"], ["vignette", "Rovinietă"], ["inspection", "ITP"], ["service", "Revizie"], ["repair", "Service"],
  ["licence", "Licență transport"], ["other_insurance", "Alte asigurări"], ["tachograph", "Verificare tahograf"], ["tax", "Impozit"], ["other", "Altele"]];
const paperName = (kind) => paperKinds.find(([k]) => k === kind)?.[1] ?? kind;
const categories = ["", "A", "A1", "B", "B1", "BE", "B1E", "C", "C1", "CE", "C1E", "F", "D", "D1", "DE", "D1E", "Tr", "Tb"];
const fuels = ["", "Benzină", "Motorină", "Benzină+GPL", "Fără"];
/** A list of the usual values; what a record already holds stays offered. */
const listed = (label, name, values, value = "") => choice(label, name, [...new Set([...values, value])].map((v) => [v, v]), value);
const day = (value) => (value ? roDate(value) : "");
const optionalDate = (title, key) => ({ title, show: (r) => day(r[key]), sort: (r) => r[key] ?? "" });
const hours = (minutes) => `${Math.floor(minutes / 60)}:${String(minutes % 60).padStart(2, "0")}`;
const clock = (text) => {
  const [h, m = "0"] = text.trim().split(":");
  const minutes = Number(h || 0) * 60 + Number(m);
  if (!Number.isInteger(minutes) || minutes < 0) throw new Error("Timpul se scrie ca ore:minute, de exemplu 00:30");
  return minutes;
};
const form = (fields, save, close) => {
  const node = el("form", { class: "form" }, ...fields);
  node.append(el("div", { class: "bar" }, button("_Salvez", () => save(values(node)), { class: "main" }), button("_Renunț", close)));
  return node;
};
const dots = (value) => value || "....................";

/** The travel order as it is filled in: the trip, the advance and the expenses to justify. */
function orderPaper({ name, job = "", purpose, destination, from, to, idCard = "", advance = "0.00", spent = "0.00", note }) {
  const shown = (text) => (Number(text) ? `${money(text)} lei` : "..............");
  const line = (text) => el("p", {}, text);
  const difference = Number(advance) - Number(spent);
  printSheet(page(...docHead("Ordin de deplasare (delegație)", "", "", [`Județul ${dots(app.firm.county)}`]),
    line("Depus decontul (numărul și data): ...................."),
    line(`Domnul / Doamna ${name}, având funcția de ${dots(job)}, este delegat pentru ${dots(purpose)} la ${dots(destination)}.`),
    line(`Durata: de la ${dots(from && stamp(from))} la ${dots(to && stamp(to))}. Se legitimează cu ${dots(idCard)}.`),
    line("Conducătorul unității: ....................    Data: ...................."),
    sheetTable(["", "Sosit (data, ora, ștampila)", "Plecat (data, ora, ștampila)"], [["La destinație", "", ""], ["La sediu", "", ""]]),
    line("Data depunerii decontului: ....................    Penalizări calculate: ...................."),
    sheetTable(["Avans spre decontare", "Lei"], [["Primit la plecare", shown(advance)], ["Primit în timpul deplasării", ".............."], ["TOTAL", shown(advance)]]),
    note ? line(note) : null,
    el("h2", {}, "Cheltuieli efectuate"),
    sheetTable(["Nr.", "Felul actului și emitentul", "Numărul și data actului", "Suma"],
      [...[1, 2, 3, 4, 5, 6].map((n) => [n, "", "", ""]), ["", "TOTAL", "", Number(spent) ? money(spent) : ""]]),
    line(`Diferența de restituit: ${difference > 0 ? `${money(difference.toFixed(2))} lei` : ".............."}, cu chitanța nr. ......... din ...........`),
    signatures([["Aprobat"], ["Verificat decont"], ["Șef compartiment"], ["Titular avans"]])));
}

async function vehicles(root) {
  root.dataset.later = "Foile de parcurs și documentele se adaugă după ce salvați mașina.";
  const rows = await book("GET", "/vehicles");
  const holder = el("div");
  const below = el("div");
  const current = rows.find((v) => v.id === app.vehicleId);
  const edit = (v) => holder.replaceChildren(form([
    field("Număr înmatriculare", "registration", v.registration ?? "", { required: true }), field("Model", "model", v.model ?? ""), listed("Categorie", "category", categories, v.category),
    listed("Carburant", "fuel", fuels, v.fuel), field("Șofer", "driver", v.driver ?? ""), field("Consum l/100 km", "consumption", v.consumption ?? "", { inputmode: "decimal" }), field("Observații", "notes", v.notes ?? ""),
    // The grey columns of the row cannot be typed, so it says where their dates come from.
    el("p", { class: "note wide" }, "Termenele din tabel vin din documentele mașinii („Adaug document”), după ce mașina este salvată."),
  ], async (read) => {
    app.vehicleId = await book(v.id ? "PUT" : "POST", v.id ? `/vehicles/${v.id}` : "/vehicles", { ...read, consumption: typed(read.consumption) });
    await open("vehicles");
    say("Mașina a fost salvată");
  }, () => holder.replaceChildren()));
  // The columns of the reference program; each date is the last one of its kind.
  const table = grid([text("Număr înmatriculare", "registration"), text("Model", "model"), text("Categorie", "category"), text("Carburant", "fuel"), optionalDate("Asigurare oblig.", "insurance"),
    optionalDate("Casco", "casco"), optionalDate("ITP", "inspection"), optionalDate("Revizie", "service"), optionalDate("Rovignetă", "vignette"), optionalDate("Alte asigurări", "other_insurance"),
    optionalDate("Licență", "licence"), optionalDate("Tahograf", "tachograph"), optionalDate("Impozit", "tax")], rows, {
    rowClass: (v) => (v.alerts.length ? "direct" : ""),
    selected: (v) => v.id === app.vehicleId,
    onselect: guarded(async (v) => { app.vehicleId = v.id; await open("vehicles"); }),
  });
  if (current) await vehicleDetail(current, rows, below, holder);
  // As the reference program, the lower tables stand there also before a vehicle is chosen.
  else below.replaceChildren(vehicleTabBar(), grid((app.vehicleTab === "trips" ? ["Șofer", "Traseu", "Data și ora plecării", "Data și ora sosirii", "Origine", "Destinație", "Distanța (KM)", "Consum (L)", "Valoare"]
    : ["Tip", "Număr", "Furnizor", "Data document", "De la", "Valabilitate", "Cost", "Explicații"]).map((title) => ({ title, show: () => "" })), []));
  show(root, "Mașini",
    el("div", { class: "bar" }, button("_Adaug", () => edit({})),
      button("_Modific", () => (current ? edit(current) : say("Selectați o mașină", true))),
      button("_Șterg", async () => {
        if (!current) return say("Selectați o mașină", true);
        await book("DELETE", `/vehicles/${current.id}`);
        app.vehicleId = null;
        await open("vehicles");
      }),
      quickSearch(() => table)),
    ...rows.flatMap((v) => v.alerts).map((a) => el("p", { class: "bad" }, a)),
    holder, table, below);
}

/** The two lower tables of a vehicle, in the order of the reference program. */
const vehicleTabBar = () => el("div", { class: "bar tabs" }, ...[["trips", "Foi de parcurs"], ["papers", "Asigurări / Revizii"]].map(([key, label]) =>
  button(label, async () => { app.vehicleTab = key; await open("vehicles"); }, { "aria-pressed": String(key === (app.vehicleTab ?? "papers")) })));

async function vehicleDetail(vehicle, vehicles, below, holder) {
  const tab = app.vehicleTab ?? "papers";
  const content = el("div");
  below.replaceChildren(el("h2", {}, vehicle.registration), vehicleTabBar(), content);
  if (tab === "papers") {
    const papers = await book("GET", `/vehicles/${vehicle.id}/papers`);
    const state = (app.paperFilter ??= { kind: "" });
    let selected = null;
    const edit = (p) => holder.replaceChildren(form([
      choice("Tip", "kind", paperKinds, p.kind ?? "insurance"), field("Nr. document", "number", p.number ?? ""), field("Data document", "document_date", p.document_date ?? (p.id ? "" : newDate()), { type: "date" }),
      field("Furnizor", "supplier", p.supplier ?? ""), field("Valabil de la", "valid_from", p.valid_from ?? newDate(), { type: "date", required: true }), field("Valabil până la", "valid_until", p.valid_until ?? "", { type: "date", required: true }),
      field("Valoare", "cost", p.cost ?? "", { inputmode: "decimal" }), field("Explicații", "notes", p.notes ?? ""),
    ], async (read) => {
      await book(p.id ? "PUT" : "POST", p.id ? `/vehicle-papers/${p.id}` : "/vehicle-papers",
        { ...read, vehicle: vehicle.id, cost: typed(read.cost), document_date: read.document_date || null, valid_from: read.valid_from || null, valid_until: read.valid_until || null });
      await open("vehicles");
      say("Documentul a fost salvat");
    }, () => holder.replaceChildren()));
    // The validity is red when it has passed and pink in its last ten days, as in the reference program.
    const soon = iso(new Date(today.getFullYear(), today.getMonth(), today.getDate() + 10));
    const validity = (p) => (p.valid_until ? el("span", { class: p.valid_until < iso(today) ? "expired" : p.valid_until <= soon ? "expiring" : "" }, roDate(p.valid_until)) : "");
    const columns = [{ title: "Tip", show: (p) => paperName(p.kind) }, text("Număr", "number"), text("Furnizor", "supplier"), optionalDate("Data document", "document_date"),
      date("De la", "valid_from"), { title: "Valabilitate", show: validity, sort: (p) => p.valid_until ?? "" }, amount("Cost", (p) => p.cost), text("Explicații", "notes")];
    content.replaceChildren(el("div", { class: "bar" }, button("Adaug document", () => edit({})),
      button("Modific documentul", () => (selected ? edit(selected) : say("Selectați un document", true))),
      button("Șterg documentul", async () => {
        if (!selected || !await ask("Ștergeți documentul?")) return;
        await book("DELETE", `/vehicle-papers/${selected.id}`);
        await open("vehicles");
      }),
      pick("Tip", "kind", "Toate tipurile", paperKinds, state.kind, { onchange: guarded(async (e) => { state.kind = e.target.value; await open("vehicles"); }) })),
    grid(columns, papers.filter((p) => !state.kind || p.kind === state.kind), { remember: (p) => { selected = p; } }),
    el("p", { class: "note" }, el("span", { class: "expired" }, "Expirat"), " ", el("span", { class: "expiring" }, "Expiră în următoarele 10 zile")),
    el("div", { class: "bar" }, button("Situație costuri", () => costs(vehicle)), button("Situația generală a costurilor", () => costs(null, vehicles))));
    return;
  }
  const trips = await book("GET", `/vehicles/${vehicle.id}/trips${query({ from: app.from, to: app.to })}`);
  let selected = null;
  const route = (t) => t.legs.map((l) => `${l.origin} - ${l.target} (${l.km} km)`).join(", ");
  const moment = (value) => (value ? stamp(value) : "");
  // A new sheet starts where the last one arrived, with its driver.
  const last = [...trips].sort((a, b) => a.departure.localeCompare(b.departure) || a.date.localeCompare(b.date)).at(-1);
  const add = () => {
    holder.replaceChildren(form([
      field("Nr. foaie", "number"), field("Data", "date", newDate(), { type: "date", required: true }), field("Șofer", "driver", last?.driver ?? vehicle.driver), field("Scopul deplasării", "purpose"),
      field("Km la plecare", "odometer_start", last?.odometer_end || "", { inputmode: "numeric" }), field("Km la sosire (gol: calculat)", "odometer_end", "", { inputmode: "numeric" }), field("Carburant alimentat (l)", "fuel", "", { inputmode: "decimal" }),
      field("Data și ora plecării", "departure", "", { type: "datetime-local" }), field("Data și ora sosirii", "arrival", "", { type: "datetime-local" }),
      field("Valoare", "value", "", { inputmode: "decimal" }), field("Normă l/100 km (gol: a mașinii)", "norm", "", { inputmode: "decimal" }),
      el("label", { class: "wide" }, "Traseu: câte o destinație pe linie, ca „Cluj - Turda - 35”", el("textarea", { name: "route", rows: "3", required: true })),
    ], async (read) => {
      const legs = read.route.split("\n").map((l) => l.trim()).filter(Boolean).map((line) => {
        const [origin, target, km] = line.split(/\s+-\s+/);
        if (!target || !/^\d+$/.test(km ?? "")) throw new Error(`Linia „${line}” nu are forma „Plecare - Destinație - km”`);
        return { origin, target, km: Number(km) };
      });
      await book("POST", "/trips", { vehicle: vehicle.id, number: read.number, date: read.date || null, driver: read.driver, purpose: read.purpose, odometer_start: Number(read.odometer_start || 0), odometer_end: Number(read.odometer_end || 0), fuel: typed(read.fuel), legs,
        departure: read.departure, arrival: read.arrival, value: typed(read.value), norm: read.norm ? typed(read.norm) : null });
      await open("vehicles");
      say("Foaia de parcurs a fost salvată");
    }, () => holder.replaceChildren()));
    // Without a date, the sheet takes that of the departure.
    const departure = holder.querySelector("[name=departure]");
    departure.addEventListener("change", () => { holder.querySelector("[name=date]").required = !departure.value; });
    const from = last?.legs.at(-1)?.target;
    if (from) holder.querySelector("textarea").value = `${from} - `;
  };
  const chosen = (work) => () => (selected ? work(selected) : say("Selectați o foaie", true));
  const printTrip = (t) => printSheet(page(...docHead("Foaie de parcurs individuală", t.number, t.date,
    [`Nr. înmatriculare: ${vehicle.registration}   Model: ${vehicle.model}`, `Carburant: ${vehicle.fuel}   Categoria de vehicul: ${vehicle.category}`]),
  sheetTable(["Șofer", "Data și ora plecării", "Data și ora sosirii", "Origine", "Destinație", "Distanța (km)", "Consum (l)", "Valoare", "Norma consum", "Observații"],
    [...t.legs.map((l, i) => [t.driver, i ? "" : moment(t.departure), i === t.legs.length - 1 ? moment(t.arrival) : "", l.origin, l.target, l.km,
      (l.km * Number(t.consumption) / 100).toFixed(2), i ? "" : money(t.value), short(t.consumption), i ? "" : t.purpose]),
    ["Total", "", "", "", "", t.km, t.normal_fuel, money(t.value), "", ""]]),
  el("p", {}, `Km la plecare ${t.odometer_start}, la sosire ${t.odometer_end}. Carburant alimentat ${t.fuel} l.`),
  signatures([["Șofer", t.driver], ["Verificat"], ["Aprobat"]])));
  content.replaceChildren(period(() => open("vehicles")),
    el("div", { class: "bar" }, button("Adaug foaie", add),
      button("Șterg foaia", chosen(async (t) => {
        if (!await ask("Ștergeți foaia de parcurs?")) return;
        await book("DELETE", `/trips/${t.id}`);
        await open("vehicles");
      })),
      button("Foaie de parcurs", chosen(printTrip)),
      button("Ordin de deplasare", chosen((t) => orderPaper({ name: t.driver, purpose: t.purpose, destination: t.legs[0]?.target, from: t.departure || t.date, to: t.arrival,
        note: `Cu autovehiculul ${vehicle.registration}. Traseu: ${route(t)}` })))),
    // The columns of the reference program, then the day, the number and the fuel bought.
    grid([text("Șofer", "driver"), { title: "Traseu", show: route }, { title: "Data și ora plecării", show: (t) => moment(t.departure), sort: (t) => t.departure },
      { title: "Data și ora sosirii", show: (t) => moment(t.arrival), sort: (t) => t.arrival }, { title: "Origine", show: (t) => t.legs[0]?.origin ?? "" },
      { title: "Destinație", show: (t) => t.legs.at(-1)?.target ?? "" }, { title: "Distanța (KM)", num: true, show: (t) => t.km }, { title: "Consum (L)", num: true, show: (t) => t.normal_fuel },
      amount("Valoare", (t) => t.value), { title: "Norma", num: true, show: (t) => short(t.consumption) }, text("Observații", "purpose"),
      date("Data", "date"), text("Nr.", "number"), { title: "Carburant alimentat (l)", num: true, show: (t) => t.fuel }], trips, { remember: (t) => { selected = t; } }));
}

/** The costs of the documents dated in an interval: of one vehicle, or of each with a total. */
function costs(vehicle, vehicles = [vehicle]) {
  const [year, month] = newDate().split("-").map(Number);
  const node = el("form", { class: "form" }, field("De la", "from", iso(new Date(year, month - 1, 1)), { type: "date" }), field("Până la", "to", iso(new Date(year, month, 0)), { type: "date" }));
  const title = vehicle ? "Situația costurilor" : "Situația generală a costurilor";
  const dialog = panel(title, node, el("div", { class: "bar" },
    button("Tipăresc", async () => {
      const { from, to } = values(node);
      dialog.close();
      const found = await book("GET", `/vehicle-papers${query({ from, to, ...(vehicle ? { vehicle: vehicle.id } : {}) })}`);
      if (!found.length) return say("Nu există documente în perioadă", true);
      const cost = (list) => money((sumOf(list, (f) => Math.round(Number(f.paper.cost) * 100)) / 100).toFixed(2));
      const blocks = [...Map.groupBy(found, (f) => f.registration)].flatMap(([registration, own]) => {
        const car = vehicles.find((v) => v.registration === registration);
        return [el("h2", {}, `${registration}  ${car?.model ?? ""}  ${car?.fuel ?? ""}`),
          sheetTable(["Tip", "Nr. doc.", "Data doc.", "Valabilitate", "Valoare"], [
            ...[...Map.groupBy(own, (f) => f.paper.kind)].flatMap(([kind, list]) => [
              ...list.map(({ paper }) => [paperName(kind), paper.number, day(paper.document_date), day(paper.valid_until), money(paper.cost)]),
              [`Total pentru ${paperName(kind)}`, "", "", "", cost(list)]]),
            [`Total costuri ${registration}`, "", "", "", cost(own)]])];
      });
      printSheet(page(...docHead(title, "", "", [`Perioada ${roDate(from)} - ${roDate(to)}`]), ...blocks, vehicle ? null : el("p", {}, el("b", {}, `Total general: ${cost(found)} lei`))));
    }, { class: "main" }), button("Renunț", () => dialog.close())));
  node.addEventListener("submit", (e) => e.preventDefault());
}

const perDayFree = (d) => (d.half_days ? (Number(d.exempt) * 2 / d.half_days / Number(d.rate)).toFixed(2) : "0.00");
const inCurrency = (d) => (Number(d.granted) * d.half_days / 2).toFixed(2);
const stamp = (moment) => `${day(moment.slice(0, 10))} ${moment.slice(11, 16)}`;

async function travelOrder(d) {
  // The advance and the expenses come from "Deconturi", on the account of the trip.
  const { advance, spent, job, id_card } = await book("GET", `/per-diem/${d.id}/travel`);
  orderPaper({ name: d.name, job, purpose: d.purpose, destination: [d.destination, d.country].filter(Boolean).join(", "), from: d.departure, to: d.arrival, idCard: id_card, advance, spent,
    note: `Diurna: ${d.half_days / 2} zile x ${money(d.granted)} ${d.currency} = ${money(d.total)} lei.` });
}

/** The trips of an interval by employee, each with what was paid and when. */
async function perDiemSheet(from, to) {
  const rows = await book("GET", `/per-diem${query({ from, to })}`);
  if (!rows.length) return say("Nu există diurne în perioadă", true);
  const head = ["Țara", "Moneda", "Curs", "Plecare", "Sosire", "Ore", "Zile", "Diurna zilnică", "Diurna", "Diurna (RON)", "Diurna (RON) impozabilă", "Plătită la"];
  const totals = (name, list) => [name, "", "", "", "", sumOf(list, (d) => d.hours), sumOf(list, (d) => d.half_days) / 2, "", "",
    money((sumOf(list, (d) => Math.round(Number(d.total) * 100)) / 100).toFixed(2)), money((sumOf(list, (d) => Math.round(Number(d.taxable) * 100)) / 100).toFixed(2)), ""];
  const groups = [...Map.groupBy(rows, (d) => `${d.name} (${d.account})`)];
  printSheet(page(...docHead("Situația diurnelor", "", "", [`Perioada ${roDate(from)} - ${roDate(to)}`]),
    ...groups.flatMap(([name, list]) => [el("h2", {}, name), sheetTable(head,
      [...list.map((d) => [d.country, d.currency, short(d.rate, 4), stamp(d.departure), stamp(d.arrival), d.hours, d.half_days / 2, money(d.granted), money(inCurrency(d)), money(d.total), money(d.taxable), day(d.paid_on)]),
        totals("Total", list)])]),
    sheetTable(head, [totals("Total general", rows)])));
}

async function perDiem(root) {
  // Every trip is listed, whatever the interval, as the reference program does.
  const [all, people, rates] = await Promise.all([book("GET", `/per-diem${query({ from: "1990-01-01", to: "9999-12-31" })}`), book("GET", "/employee-names"), book("GET", "/per-diem/rates")]);
  const state = (app.tripFilter ??= { employee: "" });
  const rows = all.filter((d) => !state.employee || String(d.employee) === state.employee);
  // The list shows the legal allowance of each country and the most that can be free of tax.
  const countries = [...new Set(rates.map((r) => r.country))].map((country) => {
    const rate = rates.filter((r) => r.country === country && r.since <= iso(today)).at(-1);
    return [country, `${country} (${money(rate.amount)} ${rate.currency}, cel mult ${money((Number(rate.amount) * 2.5).toFixed(2))})`];
  });
  const holder = el("div");
  let selected = null;
  const chosen = (work) => () => (selected ? work(selected) : say("Selectați o diurnă", true));
  const edit = (d) => {
    const computed = el("p", { class: "note" });
    // These stand far to the right in the table: typed under the row, in their turn.
    const below = (node) => { node.classList.add("below"); return node; };
    const node = el("form", { class: "form" },
      must(lookup("Salariat", "employee", people, d.employee)),
      choice("Țara destinație", "country", countries, d.country ?? "România"),
      field("Data și ora plecării", "departure", d.departure ?? "", { type: "datetime-local", required: true }), field("Data și ora sosirii", "arrival", d.arrival ?? "", { type: "datetime-local", required: true }),
      field("Moneda (goală: a țării)", "currency", d.currency ?? "", { maxlength: "3", list: "currency-list" }), field("Curs (lei pentru o unitate)", "rate", d.rate ?? "", { inputmode: "decimal" }), field("Diurna zilnică acordată", "granted", d.granted ?? "", { inputmode: "decimal" }),
      below(field("Scop", "purpose", d.purpose ?? "")), below(field("Destinație", "destination", d.destination ?? "")),
      below(field("Cont", "account", d.account ?? "", { list: "account-list", placeholder: "ex. 542.001" })), field("Data plății (dacă s-a plătit în altă parte)", "paid_on", d.paid_on ?? "", { type: "date" }));
    // What the program put in the field of the granted amount; typed over, it is the user's.
    let suggested = "";
    const body = () => {
      const v = values(node);
      const granted = v.granted && v.granted !== suggested ? typed(v.granted) : null;
      return { employee: Number(v.employee), country: v.country, currency: v.currency.toUpperCase(), departure: v.departure, arrival: v.arrival, rate: v.rate ? typed(v.rate) : null, granted, account: v.account || null, paid_on: v.paid_on || null, purpose: v.purpose, destination: v.destination };
    };
    node.append(computed, el("div", { class: "bar" },
      button("Calculez", async () => {
        const { amounts: a, currency } = await book("POST", "/per-diem/amounts", body());
        computed.textContent = `${a.hours} ore, ${a.half_days / 2} zile. Diurna legală ${money(a.legal)} ${currency}/zi, acordată ${money(a.granted)} ${currency}/zi. Total ${money(a.total)} lei, neimpozabil ${money(a.exempt)} lei, impozabil ${money(a.taxable)} lei. Neimpozabil pe zi: ${money((a.half_days ? Number(a.exempt) * 2 / a.half_days : 0).toFixed(2))} lei.`;
      }),
      el("span", { class: "note" }, "Arată zilele și sumele înainte de salvare. Se poate salva și fără."),
      button("_Salvez", async () => {
        await book(d.id ? "PUT" : "POST", d.id ? `/per-diem/${d.id}` : "/per-diem", body());
        await open("perDiem");
        say("Diurna a fost salvată");
      }, { class: "main" }), button("_Renunț", () => holder.replaceChildren())));
    // The rate of the day of departure, unless the user typed another one.
    let proposed = "";
    const rate = node.elements.rate;
    const propose = async () => {
      const v = values(node);
      const code = (v.currency.trim() || rates.find((r) => r.country === v.country)?.currency || "").toUpperCase();
      if (rate.value && rate.value !== proposed) return;
      // Lei need no rate: one proposed for another country goes away.
      if (code === "RON") {
        rate.value = proposed = "";
        return;
      }
      if (!v.departure) return;
      const found = await rateOf(code, v.departure.slice(0, 10));
      rate.value = proposed = found ? short(found.rate, 4) : "";
    };
    // The free amount of a day stands at once, as in the reference program.
    const suggest = async () => {
      const { granted } = node.elements;
      const v = values(node);
      if (!v.employee || !v.departure || !v.arrival || (granted.value && granted.value !== suggested)) return;
      const before = granted.value;
      // While something is missing, such as a rate, nothing is suggested.
      const found = await book("POST", "/per-diem/amounts", { ...body(), granted: null }).catch(() => null);
      // What was typed while the answer was on its way stays.
      if (granted.value === before) granted.value = suggested = found ? found.amounts.granted : "";
    };
    for (const name of ["employee", "country", "currency", "departure", "arrival", "rate"]) {
      node.elements[name].addEventListener("change", guarded(async () => {
        if (["country", "currency", "departure"].includes(name)) await propose();
        await suggest();
      }));
    }
    holder.replaceChildren(node);
  };
  const pay = chosen((d) => {
    const foreign = d.currency !== "RON";
    holder.replaceChildren(form([
      field("Data plății", "date", d.departure.slice(0, 10), { type: "date" }), field("Cont de plată", "account", foreign ? "5314" : "5311", { list: "account-list" }),
      field(foreign ? `Suma (${d.currency} din cont în valută, altfel lei; goală: partea neimpozabilă)` : "Suma (goală: partea neimpozabilă)", "amount", "", { inputmode: "decimal" }),
      foreign ? field("Curs plată (gol: cursul zilei)", "rate", "", { inputmode: "decimal" }) : null,
    ].filter(Boolean), async (read) => {
      await book("POST", `/per-diem/${d.id}/payment`, { date: read.date, account: read.account, amount: read.amount ? typed(read.amount) : null, rate: read.rate ? raw(read.rate) : null });
      await open("perDiem");
      say("Plata a fost înregistrată");
    }, () => holder.replaceChildren()));
  });
  const situation = () => {
    const node = el("form", { class: "form" }, field("De la", "from", `${newDate().slice(0, 7)}-01`, { type: "date" }), field("Până la", "to", newDate(), { type: "date" }));
    const dialog = panel("Situație diurne", node, el("div", { class: "bar" },
      button("Tipăresc", async () => {
        const { from, to } = values(node);
        dialog.close();
        await perDiemSheet(from, to);
      }, { class: "main" }), button("Renunț", () => dialog.close())));
    node.addEventListener("submit", (e) => e.preventDefault());
  };
  const table = grid([text("Salariat", "name"), text("Țara destinație", "country"), text("Moneda", "currency"), { title: "Plecare", show: (d) => stamp(d.departure) },
    { title: "Curs", num: true, show: (d) => short(d.rate, 4) }, { title: "Sosire", show: (d) => stamp(d.arrival) }, { title: "Ore", num: true, show: (d) => d.hours }, { title: "Zile", num: true, show: (d) => d.half_days / 2 },
    { title: "Legală/zi", num: true, show: (d) => money(d.legal) }, { title: "Neimpozabilă/zi", num: true, show: (d) => money(perDayFree(d)) }, { title: "Acordată/zi", num: true, show: (d) => money(d.granted) },
    { title: "Diurna (moneda)", num: true, show: (d) => money(inCurrency(d)) }, amount("Total (lei)", (d) => d.total), amount("Neimpozabil", (d) => d.exempt), amount("Impozabil", (d) => d.taxable),
    text("Cont", "account"), optionalDate("Data plății", "paid_on"), amount("Plătit", (d) => d.paid), text("Scop", "purpose"), text("Destinație", "destination")], rows, { remember: (d) => { selected = d; } });
  show(root, "Diurne", el("div", { class: "bar" }, pick("Salariat", "employee", "Toți salariații", people.map((p) => [String(p.id), p.name]), state.employee, {
    onchange: guarded(async (e) => { state.employee = e.target.value; await open("perDiem"); }),
  })),
    el("div", { class: "bar" }, button("_Adaug", () => edit({})), button("_Modific", chosen(edit)),
      button("_Șterg", chosen(async (d) => {
        if (!await ask(`Ștergeți diurna ${d.name}?`)) return;
        await book("DELETE", `/per-diem/${d.id}`);
        await open("perDiem");
      })),
      button("_Plata", pay),
      button("Trec în stat", chosen(async (d) => say(`Diurnă impozabilă în stat: ${money(await book("POST", `/per-diem/${d.id}/payroll`, {}))} lei`))),
      button("Ordin de deplasare", chosen(travelOrder)),
      button("Situația diurnelor", situation)),
    holder, table);
}

const sumOf = (list, read) => list.reduce((s, r) => s + read(r), 0);
const lei = (list) => money((sumOf(list, (r) => Math.round(Number(r.value) * 100)) / 100).toFixed(2));
const units = (list) => money(sumOf(list, (r) => Number(r.quantity)).toFixed(4));
// Two digits of the hours, as the reference program writes the time of a norm.
const clocked = (minutes) => hours(minutes).padStart(5, "0");

/** What was made, grouped by employee or by norm, on paper with the totals of each group. */
function normSheet(rows, key, title, first, span) {
  const line = (r) => [first.read(r), roDate(r.date), r.unit, clocked(r.minutes), money(Number(r.quantity).toFixed(4)), clocked(r.total_minutes), money(short(r.price, 2)), money(r.value)];
  const total = (name, list) => [name, "", "", "", units(list), clocked(sumOf(list, (r) => r.total_minutes)), "", lei(list)];
  const groups = [...Map.groupBy(rows, (r) => r[key])];
  printSheet(page(...docHead(title, "", "", [`Perioada ${roDate(span.from)} - ${roDate(span.to)}`]),
    ...groups.flatMap(([name, list]) => [el("h2", {}, name),
      sheetTable([first.title, "Data", "UM", "Ore", "Cantitate", "Total ore", "Preț", "Valoare"], [...list.map(line), total("Total", list)])]),
    sheetTable(["", "", "", "", "Cantitate", "Total ore", "", "Valoare"], [total("Total general", rows)])));
}

async function workNorms(root) {
  const span = spanOf(root);
  const state = (app.normFilter ??= { norm: "", employee: "" });
  const [all, norms, people, items] = await Promise.all([book("GET", `/work-records${query({ from: span.from, to: span.to })}`), book("GET", "/norms"), book("GET", "/employee-names"), book("GET", "/items")]);
  const rows = all.filter((r) => (!state.norm || String(r.norm) === state.norm) && (!state.employee || String(r.employee) === state.employee));
  const holder = el("div");
  const listed = el("div");
  let selected = null;
  // A norm is a manufactured article or a performed service.
  const normFields = (n) => [
    field("Denumire", "name", n.name ?? "", { list: "norm-items", required: true }), el("datalist", { id: "norm-items" }, ...items.map((i) => el("option", { value: i.name }))), field("UM", "unit", n.unit ?? "", { list: "unit-list" }),
    field("Ore (oo:mm)", "time", n.minutes === undefined ? "" : hours(n.minutes)), field("Valoare", "price", n.price === undefined ? "" : short(n.price, 2), { inputmode: "decimal" })];
  const saveNorm = (n, read) => book(n.id ? "PUT" : "POST", n.id ? `/norms/${n.id}` : "/norms", { name: read.name, unit: read.unit, minutes: clock(read.time || "0"), price: raw(read.price) });
  const norm = (n) => holder.replaceChildren(form(normFields(n), async (read) => {
    await saveNorm(n, read);
    await open("workNorms");
  }, () => holder.replaceChildren()));
  const record = (r) => {
    const names = el("datalist", { id: "norm-names" }, ...norms.map((n) => el("option", { value: n.name }, n.unit)));
    const known = (name) => (name === r.norm_name ? r.norm : norms.find((n) => n.name.toLocaleLowerCase("ro") === name.toLocaleLowerCase("ro"))?.id);
    const node = form([
      field("Data", "date", r.date ?? newDate(), { type: "date", required: true }), must(lookup("Salariat", "employee", people, r.employee)),
      field("Norma", "norm_name", r.norm_name ?? "", { list: names.id, placeholder: "alegeți sau scrieți numele", required: true }), names,
      field("Cantitate", "quantity", r.quantity === undefined ? "" : short(r.quantity), { inputmode: "decimal" }), field("Explicație", "note", r.note ?? ""),
    ], async (read) => {
      if (!read.employee) return say("Alegeți salariatul", true);
      const id = known(read.norm_name);
      if (!id) return say("Alegeți norma", true);
      await book(r.id ? "PUT" : "POST", r.id ? `/work-records/${r.id}` : "/work-records", { date: read.date, employee: Number(read.employee), norm: id, quantity: raw(read.quantity), note: read.note });
      await open("workNorms");
    }, () => holder.replaceChildren());
    // An unknown name can be defined on the spot, as soon as it is typed.
    const typedName = node.querySelector('[name="norm_name"]');
    typedName.addEventListener("change", guarded(async () => {
      const name = typedName.value.trim();
      if (!name || known(name)) return;
      if (!(await ask(`Norma „${name}” nu există. Doriți să o adăugați?`, true))) {
        typedName.value = "";
        return;
      }
      const definition = form(normFields({ name, unit: items.find((i) => i.name === name)?.unit }), async (read) => {
        const id = await saveNorm({}, read);
        norms.push({ id, name: read.name, unit: read.unit });
        names.append(el("option", { value: read.name }, read.unit));
        typedName.value = read.name;
        dialog.close();
      }, () => { typedName.value = ""; dialog.close(); });
      const dialog = panel("Normă nouă", definition);
    }));
    holder.replaceChildren(node);
  };
  const columns = [date("Data", "date"), text("Salariat", "employee_name"), text("Norma", "norm_name"), text("UM", "unit"), { title: "Ore/UM", num: true, show: (r) => clocked(r.minutes) },
    { title: "Cantitate", num: true, show: (r) => money(Number(r.quantity).toFixed(4)), total: units },
    { title: "Total ore", num: true, show: (r) => clocked(r.total_minutes), total: (list) => clocked(sumOf(list, (r) => r.total_minutes)) },
    { title: "Preț", num: true, show: (r) => money(short(r.price, 2)) }, amount("Valoare", (r) => r.value, (list) => (sumOf(list, (r) => Math.round(Number(r.value) * 100)) / 100).toFixed(2)), text("Explicație", "note")];
  const known = () => grid([text("Denumire", "name"), text("UM", "unit"), { title: "Valoare", num: true, show: (n) => money(short(n.price, 2)) }, { title: "Ore", num: true, show: (n) => clocked(n.minutes) }], norms, { onselect: norm });
  show(root, "Normare", periodOf(root, (v) => { state.norm = v.norm; state.employee = v.employee; return open("workNorms"); },
    pick("Norma", "norm", "Toate normele", norms.map((n) => [String(n.id), n.name]), state.norm),
    pick("Salariat", "employee", "Toți salariații", people.map((p) => [String(p.id), p.name]), state.employee)),
  el("div", { class: "bar" }, button("_Adaug", () => record({})),
    button("_Modific", () => (selected ? record(selected) : say("Selectați o poziție", true))),
    button("_Șterg", async () => {
      if (!selected || !await ask("Ștergeți poziția?")) return;
      await book("DELETE", `/work-records/${selected.id}`);
      await open("workNorms");
    }),
    button("_Lista norme", () => listed.replaceChildren(el("h2", {}, "Lista normelor"), el("div", { class: "bar" }, button("Normă nouă", () => norm({}))), known())),
    button("Pe salariați", () => normSheet(rows, "employee_name", "Situația realizărilor normate", { title: "Norma", read: (r) => r.norm_name }, span)),
    button("Pe norme", () => normSheet(rows, "norm_name", "Situația realizărilor pe norme", { title: "Salariat", read: (r) => r.employee_name }, span))),
  el("p", { class: "note" }, `${norms.length ? "" : "Nu există încă norme: definiți-le întâi cu butonul „Lista norme”. "}Normele nu intră în statul de salarii.`),
  holder, grid(columns, rows, { total: rows, remember: (r) => { selected = r; } }), listed);
}

export const fleetScreens = { vehicles, perDiem, workNorms };
