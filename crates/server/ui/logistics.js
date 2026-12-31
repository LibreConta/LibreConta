// The Intrastat declaration and SGR packaging.
import { download } from "./files.js";
import { intrastatSheet } from "./intrastat-print.js";
import { docHead, materials, page } from "./goods.js";
import { printSheet, sum, table as sheetTable } from "./panel.js";
import { preview } from "./printing.js";
import { periodOf, pick, spanOf } from "./report.js";
import { amount, app, ask, book, button, check, choice, date, el, field, grid, guarded, iso, lookup, money, open, query, roDate, say, short, show, text, today, typed, values, newDate } from "./ui.js";

const flows = [["arrivals", "Declarație de introducere"], ["dispatches", "Declarație de expediere"], ["config", "Configurare"]];
// The order is that of the declaration in the reference program; the value of the goods stands before the transport.
const rowInputs = [["origin", "Țara de origine"], ["consignment", "Țara de expediere"], ["net_mass", "Masa netă (kg)"], ["supplementary_quantity", "Nr. unități supl."],
  ["supplementary_unit", "UM supl."], ["transport", "Transport"], ["invoice_value", "Valoare facturată"], ["statistical_value", "Valoare statistică"],
  ["nature_a", "Natura tranz. A"], ["nature_b", "Natura tranz. B"], ["terms", "Termeni livrare"], ["mode", "Mod transp."]];

const typedList = (codes, blank = true) => [...(blank ? [["", ""]] : []), ...codes.map(([code, name]) => [code, `${code} ${name}`])];

/** `Configurare`: the contact, the third party that files, and the presets of each flow. */
async function configuration(reload) {
  const [saved, { versions, intrastat: codes }, counties] = await Promise.all([book("GET", "/declarations/intrastat/-"), book("GET", "/fiscal-codes"), book("GET", "/counties")]);
  const line = (key, label, props) => field(label, key, saved[key] ?? "", props);
  const block = (title, ...nodes) => el("fieldset", { class: "form block" }, el("legend", {}, title), ...nodes);
  // A preset that was common to both flows stands in each until it is changed.
  const preset = (flow, key) => saved[`${flow}_${key}`] ?? saved[key] ?? "";
  const presets = (flow, title) => block(title,
    ...(flow === "arrivals" ? [["transport_in_value", "Transport inclus în valoarea bunurilor"], ["transport_in_statistical", "Transport inclus în valoarea statistică"]].map(([key, label]) =>
      check(label, `${flow}_${key}`, preset(flow, key) === "1", { title: "Bifat: valoarea bunurilor conține deja transportul, deci el nu se mai adaugă" })) : []),
    check("Preluare valori din declarațiile anterioare, în funcție de terț și articol", `${flow}_previous`, preset(flow, "previous") === "1"),
    ...[["nature_a", "Natura tranzacție A"], ["nature_b", "Natura tranzacție B"], ["terms", "Termeni livrare"], ["mode", "Mod transport"]].map(([key, label]) => choice(label, `${flow}_${key}`, typedList(codes[key]), preset(flow, key))),
    field("Țara origine", `${flow}_origin`, preset(flow, "origin"), { maxlength: 2, size: 4 }),
    check("Țara de origine coincide cu cea de expediere", `${flow}_same_origin`, preset(flow, "same_origin") === "1"));
  const county = choice("Județ", "dtp_county", [["", ""], ...counties.map((c) => [String(c.number), c.name])], saved.dtp_county ?? "");
  const locality = choice("Localitatea", "dtp_locality", [["", ""]], "");
  const localities = async () => {
    const chosen = counties.find((c) => String(c.number) === county.querySelector("select").value);
    const found = chosen ? await book("GET", `/localities${query({ county: chosen.code })}`) : [];
    // A code that was typed before the lists keeps its place until another is chosen.
    if (saved.dtp_locality && !county.dataset.changed && !found.some((l) => String(l.siruta) === saved.dtp_locality)) found.push({ siruta: saved.dtp_locality, name: `cod ${saved.dtp_locality}` });
    locality.querySelector("select").replaceChildren(el("option", { value: "" }, ""), ...found.map((l) => el("option", { value: String(l.siruta), selected: String(l.siruta) === saved.dtp_locality }, l.name)));
  };
  county.addEventListener("change", guarded(async () => { county.dataset.changed = "1"; await localities(); }));
  await localities();
  const node = el("div", { class: "form blocks" },
    el("div", {},
      block("Persoana de contact", line("contact_last", "Nume"), line("contact_first", "Prenume"), field("Poziție / funcție", "contact_position", saved.contact_position ?? "ADMINISTRATOR"), line("contact_phone", "Telefon"), line("contact_email", "Email")),
      block("Declarant terț", check("Declarant terț", "dtp", saved.dtp === "1"), line("dtp_cui", "Cod fiscal"), line("dtp_name", "Denumire"), county, locality, line("dtp_street", "Strada"), line("dtp_number", "Număr"), line("dtp_block", "Bloc"),
        line("dtp_stair", "Scara"), line("dtp_apartment", "Apartament"), line("dtp_postal", "Cod poștal"))),
    el("div", {}, block("Pragul Intrastat al anului, în lei (de la INS)", line("threshold_arrivals", "Introduceri", { inputmode: "numeric" }), line("threshold_dispatches", "Expedieri", { inputmode: "numeric" })),
      presets("arrivals", "Declarație de introducere: valori prestabilite (opțional)"), presets("dispatches", "Declarație de expediere: valori prestabilite (opțional)")),
    el("details", {}, el("summary", {}, "Versiunile nomenclatoarelor din fișier"), block("", ...versions.map(([key, element]) => line(key, element)))));
  node.append(el("div", { class: "bar" }, button("_Salvez configurarea", async () => {
    const read = Object.fromEntries(Object.entries(values(node)).map(([key, value]) => [key, typeof value === "boolean" ? (value ? "1" : "0") : value]));
    // The common presets of before are now those of each flow.
    const common = Object.fromEntries(["origin", "nature_a", "nature_b", "terms", "mode", "transport_in_value", "transport_in_statistical"].filter((key) => saved[key]).map((key) => [key, ""]));
    await book("PUT", "/declarations/intrastat/-", { ...common, ...read });
    await reload();
    say("Salvat");
  }, { class: "main" })));
  return node;
}

/** Whether the declaration is owed: from January when the year before passed the threshold, else
 * from the month in which the year of the month passes it. */
function mustFile(threshold, [[before, then], [year, now]]) {
  const limit = Number(String(threshold ?? "").replace(/[\s.]/g, ""));
  if (!limit) return "Scrieți pragul anului în „Configurare”, ca programul să spună dacă depuneți declarația.";
  if (then > limit) return `Pragul de ${limit} lei a fost depășit în ${before}: declarația este obligatorie în ${year}.`;
  if (now > limit) return `Pragul de ${limit} lei a fost depășit în ${year}: declarația este obligatorie din luna depășirii.`;
  return `Sub pragul de ${limit} lei: declarația nu este obligatorie.`;
}

async function intrastat(root) {
  // The month before that of a new record, as the reference program opens.
  app.intrastat ??= { flow: "arrivals", month: iso(new Date(Number(newDate().slice(0, 4)), Number(newDate().slice(5, 7)) - 2, 1)).slice(0, 7) };
  const state = app.intrastat;
  const reload = () => open("intrastat");
  const tabBar = el("div", { class: "bar" }, ...flows.map(([key, label]) => button(label, async () => {
    state.flow = key;
    await reload();
  }, { "aria-pressed": String(key === state.flow) })));
  if (state.flow === "config") return show(root, "Declarația Intrastat", tabBar, await configuration(reload));
  const form = `intrastat-${state.flow}`;
  const [data, typedFields, saved, { intrastat: codes }] = await Promise.all([book("GET", `/intrastat/${state.month}/${state.flow}`), book("GET", `/declarations/${form}/${state.month}`), book("GET", "/declarations/intrastat/-"), book("GET", "/fiscal-codes")]);
  // `Tip generare` stands on the declaration, as in the reference program, and is kept with the configuration.
  const generation = choice("Tip generare", "generation", [["", "Standard (fără valoare statistică)"], ["extended", "Extinsă (cu valoare statistică)"]], saved.generation === "extended" ? "extended" : "");
  generation.addEventListener("change", guarded(async (e) => {
    await book("PUT", "/declarations/intrastat/-", { generation: e.target.value });
    await reload();
  }));
  const save = async (fields) => { await book("PUT", `/declarations/${form}/${state.month}`, fields); await reload(); };
  const cell = (key, label) => ({
    title: label,
    // A code is chosen by its name; the closed list shows the code only, as in the reference program.
    show: (row) => (codes[key] ? el("select", { class: "coded", "aria-label": `${label} ${row.number} ${row.product}`, title: codes[key].find(([code]) => code === row[key])?.[1] ?? "",
      onchange: guarded((e) => save({ [`${row.line}:${key}`]: e.target.value })) }, ...typedList(codes[key].some(([code]) => code === row[key]) || !row[key] ? codes[key] : [[row[key], "(cod necunoscut)"], ...codes[key]])
      .map(([code, name]) => el("option", { value: code, selected: code === row[key] }, name))) : el("input", { value: row[key], size: 8, "aria-label": `${label} ${row.number} ${row.product}`,
      onchange: guarded((e) => save({ [`${row.line}:${key}`]: e.target.value.trim() })) })),
    sort: (row) => String(row[key]),
  });
  const inputs = rowInputs.filter(([key]) => state.flow === "arrivals" || !["transport", "consignment"].includes(key));
  const goodsValue = { title: "Valoare bunuri", num: true, show: (r) => r.value };
  const columns = inputs.map(([key, label]) => cell(key, label));
  columns.splice(inputs.findIndex(([key]) => key === "supplementary_unit") + 1, 0, goodsValue);
  // Goods for own use often have no article: their code is typed here and nowhere else.
  const typedCode = cell("nc_code", "Cod NC");
  const code = { ...typedCode, show: (r) => (r.typed_code ? typedCode.show(r) : r.nc_code) };
  const table = grid([code, ...columns,
    { title: "Prel.", show: (r) => el("input", { type: "checkbox", checked: !r.excluded, "aria-label": `Prel. ${r.number} ${r.product}`,
      onchange: guarded((e) => save({ [`${r.line}:excluded`]: e.target.checked ? "" : "1" })) }) },
    text("Nr. doc.", "number"), date("Data", "date"), text("Cod produs", "product_code"), text("Produs", "product"), text("Partener", "partner"),
    text("Cod TVA partener", "partner_tax_code"), text("Țara", "partner_country"), { title: "Cantitate", num: true, show: (r) => short(r.quantity) }, text("UM", "unit")], data.rows);
  const monthField = field("Luna", "month", state.month, { type: "month" });
  monthField.addEventListener("change", guarded(async (e) => { state.month = e.target.value; await reload(); }));
  // As the reference program, a month without rows is a nil declaration by itself.
  const kinds = [["nil", "Nulă (fără operațiuni)"], ["new", "Nouă (Declarație inițială)"], ["revised", "Revizuită (Declarație rectificativă)"]];
  const taken = data.rows.some((r) => !r.excluded);
  const kind = choice("Tip declarație", "kind", kinds, !taken ? "nil" : typedFields.revised === "1" ? "revised" : "new");
  kind.addEventListener("change", guarded(async (e) => {
    if (e.target.value !== "nil") return save({ revised: e.target.value === "revised" ? "1" : "" });
    if (taken) say("Luna are operațiuni preluate. Debifați-le la „Prel.” pentru o declarație nulă", true);
    return undefined;
  }));
  const make = async () => download(await book("GET", `/intrastat/${state.month}/${state.flow}/xml?nil=${kind.querySelector("select").value === "nil"}`));
  // The cost of a transport invoice, shared between the taken rows by their value.
  const cost = el("input", { inputmode: "decimal", size: 10, "aria-label": "Valoare transport de repartizat" });
  const share = button("Repartizez transportul", async () => {
    const total = Math.round(Number(typed(cost.value)));
    const rows = data.rows.filter((r) => !r.excluded);
    const goods = rows.reduce((s, r) => s + r.value, 0);
    if (!(total >= 0) || !goods) return say("Completați valoarea transportului", true);
    let left = total;
    const parts = rows.map((r, at) => {
      const part = at === rows.length - 1 ? left : Math.round((total * r.value) / goods);
      left -= part;
      return [`${r.line}:transport`, String(part)];
    });
    await save(Object.fromEntries(parts));
  });
  const forget = button("Șterg datele tastate ale lunii", async () => {
    if (!(await ask("Valorile completate și bifele lunii se pierd. Continuați?"))) return;
    await save(Object.fromEntries(Object.keys(typedFields).filter((k) => k.includes(":")).map((k) => [k, ""])));
  });
  // The taken rows as they are declared, with their totals.
  const title = flows.find(([key]) => key === state.flow)[1];
  const declaration = () => intrastatSheet(state.flow, state.month, data, saved, typedFields);
  forget.classList.add("loses");
  // The three choices decide the file, so they stand first; the commands follow on their own line.
  show(root, "Declarația Intrastat", tabBar, el("div", { class: "bar" }, monthField, kind, generation, el("span", { class: "row-break" }),
    button("_Actualizare date", reload), button("Generare XML", make), button("_Tipărire", async () => printSheet(await declaration())),
    // The preview also prints to PDF, exports to Excel and sends by e-mail.
    button("Previzualizare și e-mail", async () => {
      const made = await declaration();
      preview(`${title} ${state.month}`, () => [made]);
    }), forget),
  ...(state.flow === "arrivals" ? [el("div", { class: "bar" }, "Transport de repartizat:", cost, share)] : []),
  el("p", {}, `${state.flow === "arrivals" ? "Introduceri" : "Expedieri"} intra-UE (estimativ, fără TVA): ${data.years.map(([year, total]) => `${year}: ${total} lei`).join("; ")}. ${mustFile(saved[`threshold_${state.flow}`], data.years)}`),
  ...(data.rows.some((r) => !r.excluded && r.nc_code.length !== 8) ? [el("p", { class: "note" }, "Rândurile fără cod NC sunt bunuri fără articol, de exemplu utilaje, piese sau consumabile pentru folosință proprie. Completați codul și masa netă. Debifați „Prel.” la servicii și la bunurile trimise pentru reparație sau folosite temporar.")] : []),
  el("p", { class: "note" }, `În luna aleasă: bunuri estimate la ${data.estimate} lei; facturat: ${data.rows.filter((r) => !r.excluded).reduce((s, r) => s + r.invoice_value, 0)} lei, masă netă ${data.rows.filter((r) => !r.excluded).reduce((s, r) => s + r.net_mass, 0)} kg.`),
  el("div", { class: "printout" }, table));
}


async function sgr(root) {
  const reload = () => open("sgr");
  const span = spanOf(root);
  const state = (app.packages ??= { warehouse: "", partner: "", item: "", material: "" });
  const [items, catalog, report] = await Promise.all([book("GET", "/sgr/items"), book("GET", "/items"), book("GET", `/sgr/report${query({ ...span, ...(state.warehouse && { warehouse: state.warehouse }), ...(state.partner && { partner: state.partner }) })}`)]);
  const [warehouses, suppliers, customers] = await Promise.all(["/warehouses", "/suppliers", "/customers"].map((path) => book("GET", path)));
  report.packaging = report.packaging.filter((p) => (!state.item || String(p.item) === state.item) && (!state.material || p.material === state.material));
  report.movements = report.movements.filter((m) => report.packaging.some((p) => p.item === m.item));
  const packaging = new Set(catalog.filter((i) => i.item_type === "GR").map((i) => i.id));
  const bottles = items.filter((i) => packaging.has(i.item));
  const others = items.filter((i) => !packaging.has(i.item));
  const article = (b) => ({ id: b.item, code: b.code, name: b.name, barcode: catalog.find((i) => i.id === b.item)?.barcode });
  const config = el("form", { class: "form" },
    lookup("Ambalaj", "bottle", bottles.map(article), ""),
    field("Volum (ml)", "volume", "", { inputmode: "numeric" }), choice("Material", "material", materials, ""));
  config.append(el("div", { class: "bar" }, button("Salvez ambalajul", async () => {
    const v = values(config);
    await book("PUT", "/sgr/items", { item: Number(v.bottle), volume: v.volume ? Number(v.volume) : null, material: v.material });
    app.packagesOpen = true;
    await reload();
    say("Salvat");
  })));
  const link = el("form", { class: "form" },
    lookup("Articol vândut", "item", others.map(article), ""),
    lookup("Ambalaj SGR", "packaging", bottles.filter((b) => b.volume).map(article), ""));
  link.append(el("div", { class: "bar" }, button("Salvez asocierea", async () => {
    const v = values(link);
    await book("PUT", "/sgr/items", { item: Number(v.item), packaging: v.packaging ? Number(v.packaging) : null });
    app.packagesOpen = true;
    await reload();
    say("Salvat");
  })));
  const quantity = (title, key) => ({ title, num: true, show: (r) => short(r[key]), sort: (r) => Number(r[key]) });
  const unitPrice = { title: "Preț", num: true, show: (r) => money(short(r.price, 2)), sort: (r) => Number(r.price) };
  // A packaging without movements shows 0.00, as its quantities show 0.
  const summed = (title, key) => ({ ...amount(title, (r) => r[key], (all) => sum(all, (r) => r[key])), show: (r) => money(r[key]) });
  const records = el("div");
  const titled = (words, table_) => records.replaceChildren(el("h2", {}, words), table_);
  // Both tables with the columns of the reference program, in its order.
  const showRecords = (chosen) => titled(chosen ? `Mișcările ambalajului ${chosen.name}` : "Mișcările ambalajelor", grid([date("Data", "date"), text("Nr. document", "document"),
    text("Terț", "partner"), text("Cod", "code"), text("Gestiune", "warehouse"), quantity("Cant. intrată", "received"), quantity("Cant. ieșită", "issued"), unitPrice,
    amount("Valoare intrată", (r) => r.received_value), amount("Valoare ieșită", (r) => r.issued_value)],
  chosen ? report.movements.filter((m) => m.item === chosen.item) : report.movements));
  const table = grid([text("Denumire ambalaj", "name"), text("Cod", "code"), text("UM", "unit"), { title: "Tip material", show: (r) => materials.find((m) => m[0] === r.material)?.[1] ?? "" },
    { title: "Greutate (kg)", num: true, show: (r) => (Number(r.weight) ? short(r.weight) : "") }, { title: "Volum (ml)", num: true, show: (r) => r.volume },
    quantity("Stoc inițial", "opening"), quantity("Cant. intrată", "received"), quantity("Cant. ieșită", "issued"), quantity("Stoc final", "closing"), unitPrice,
    summed("Sold inițial", "opening_value"), summed("Val. intrată", "received_value"), summed("Val. ieșită", "issued_value"), summed("Sold final", "closing_value")],
  report.packaging, { total: report.packaging, onselect: guarded(showRecords) });
  const interval = () => `Perioada ${roDate(span.from)} - ${roDate(span.to)}`;
  const counted = (rows, key) => short(rows.reduce((s, r) => s + Number(r[key]), 0).toFixed(3));
  const material = (m) => materials.find((x) => x[0] === m)?.[1] ?? "";
  // The table on the screen, with its totals.
  const valueKeys = ["opening_value", "received_value", "issued_value", "closing_value"];
  const printTable = () => printSheet(page(...docHead("Situația ambalajelor SGR", "", "", [interval()]),
    sheetTable(["Denumire ambalaj", "Cod", "UM", "Tip material", "Greutate (kg)", "Volum (ml)", "Stoc inițial", "Cant. intrată", "Cant. ieșită", "Stoc final", "Preț", "Sold inițial", "Val. intrată", "Val. ieșită", "Sold final"],
      [...report.packaging.map((p) => [p.name, p.code, p.unit, material(p.material), Number(p.weight) ? short(p.weight) : "", p.volume, short(p.opening), short(p.received), short(p.issued), short(p.closing), money(short(p.price, 2)), ...valueKeys.map((key) => money(p[key]))]),
        ["Total general", "", "", "", "", "", counted(report.packaging, "opening"), counted(report.packaging, "received"), counted(report.packaging, "issued"), counted(report.packaging, "closing"), "",
          ...valueKeys.map((key) => money(sum(report.packaging, (p) => p[key])))]])));
  // Under each packaging the documents that moved it.
  const printDocuments = () => printSheet(page(...docHead("Situația detaliată a ambalajelor SGR", "", "", [interval()]),
    ...report.packaging.map((p) => {
      const moves = report.movements.filter((m) => m.item === p.item);
      return el("section", {}, el("h3", {}, `${p.name} (${p.code}) ${material(p.material)}`), el("p", {}, `Stoc inițial: ${short(p.opening)}`),
        sheetTable(["Data", "Nr. doc.", "Terț", "Cod", "Gestiune", "Cant. intrată", "Cant. ieșită", "Valoare intrată", "Valoare ieșită"],
          [...moves.map((m) => [roDate(m.date), m.document, m.partner, m.code, m.warehouse, short(m.received), short(m.issued), money(m.received_value), money(m.issued_value)]),
            ["Total", "", "", "", "", counted(moves, "received"), counted(moves, "issued"), money(sum(moves, (m) => m.received_value)), money(sum(moves, (m) => m.issued_value))]]),
        el("p", {}, `Stoc final: ${short(p.closing)}`));
    })));
  // Each day with movements on its own page: the packaging that moved that day.
  const printDays = () => {
    const days = [...new Set(report.days.map((d) => d.date))];
    if (!days.length) return say("Nu există mișcări în perioadă", true);
    const name = (id) => report.packaging.find((p) => p.item === id)?.name ?? "";
    printSheet(...days.map((day) => {
      const rows = report.days.filter((d) => d.date === day);
      const values = report.movements.filter((m) => m.date === day);
      return page(...docHead("Situația ambalajelor SGR", "", day, []), sheetTable(["Ambalaj", "Intrate", "Ieșite"],
        [...rows.map((r) => [name(r.item), short(r.received), short(r.issued)]), ["Total", counted(rows, "received"), counted(rows, "issued")]]),
      el("p", {}, `Valoarea mișcărilor din zi: ${money(sum(values, (m) => m.value))}`));
    }));
  };
  const perDay = () => {
    const name = (id) => report.packaging.find((p) => p.item === id)?.name ?? "";
    records.replaceChildren(el("h2", {}, "Cumulat pe zile"), grid([date("Data", "date"), { title: "Ambalaj", show: (r) => name(r.item) },
      quantity("Intrate", "received"), quantity("Ieșite", "issued")], report.days));
  };
  showRecords(null);
  const named = (rows) => rows.map((r) => [String(r.id), r.name, r]);
  // What a packaging is, and which articles come in it, is set in a window of its own.
  const holder = el("div", { class: "holder" });
  const setUp = () => holder.replaceChildren(el("h2", {}, "Ambalaje și asocieri"), el("section", {}, el("h3", {}, "Ambalaje (articole de tip „Ambalaje SGR”)"), config, el("h3", {}, "Articole care vin într-un ambalaj"), link));
  // After a save it stands open again, with the new lists.
  if (app.packagesOpen) { app.packagesOpen = false; setUp(); }
  show(root, "Situație ambalaje SGR", periodOf(root, (v) => { for (const key of Object.keys(state)) state[key] = v[key]; return reload(); },
    pick("Gestiune", "warehouse", "Toate gestiunile", named(warehouses), state.warehouse), pick("Terț", "partner", "Toți terții", named([...suppliers, ...customers]), state.partner),
    pick("Ambalaj", "item", "Toate ambalajele", bottles.map((b) => [String(b.item), b.name]), state.item), pick("Material", "material", "Toate materialele", materials.slice(1), state.material),
    // It sets things up and prints nothing, so it stands apart from the print buttons.
    button("Ambalaje și asocieri", setUp, { class: "set-apart" }), button("Cumulat pe zile", perDay), button("Situație", printTable), button("Situație detaliată", printDocuments), button("Tipărire pe zile", printDays)), holder, table, records);
}

export const logisticsScreens = { intrastat, sgr };
