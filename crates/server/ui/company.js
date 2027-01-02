// Company setup: general information, automatic accounts, the further options of
// "Setări diverse", and the price lists and VAT change of the items.
import { table } from "./panel.js";
import { updateChart } from "./chart.js";
import { declarationButtons } from "./files.js";
import { app, ask, book, button, check, choice, el, field, grid, guarded, idOrNull, lookup, newDate, open, query, refresh, roDate, say, screens, short, show, typed, values, newLine, must } from "./ui.js";

const accountingTypes = [["commercial", "Societăți comerciale"], ["nonprofit", "Persoană juridică fără scop patrimonial"],
  ["nonbank", "Instituție financiară non-bancară"], ["broker", "Broker de asigurări / reasigurări"]];
const cashRegisters = ["", "DATECS", "ACTIVA", "PARTNER", "INCOTEX SUCCES M7", "CUSTOM", "DAISY", "OLIVETTI", "SAMSUNG"];

const saveOptions = async (changed) => {
  await book("PUT", "/company-options", { ...app.options, ...changed });
  await refresh();
};

const changeKinds = { vat: "Perioada TVA", cash_vat: "TVA la încasare", tax: "Tipul de impozit" };
const changeValues = {
  vat: [["monthly", "Lunar"], ["quarterly", "Trimestrial"], ["none", "Neplătitor"]],
  cash_vat: [["yes", "Se aplică"], ["no", "Nu se aplică"]],
  tax: [["profit", "Impozit pe profit"], ["micro", "Impozit pe veniturile microîntreprinderilor"]],
};

/** The changes of status with the day each took effect; the newest of a kind sets the company. */
async function fiscalChanges(holder) {
  const rows = await book("GET", "/fiscal-changes");
  let selected = null;
  const editor = el("div");
  const done = async (message) => {
    await refresh();
    await open("companyInfo");
    say(message);
  };
  const edit = (change) => {
    const what = choice("Tip operațiune", "kind", Object.entries(changeKinds), change.kind ?? "vat");
    const value = choice("Noua valoare", "value", changeValues[change.kind ?? "vat"], change.value ?? "monthly");
    what.querySelector("select").addEventListener("change", (e) => {
      value.querySelector("select").replaceChildren(...changeValues[e.target.value].map(([key, label]) => el("option", { value: key }, label)));
    });
    const form = el("form", { class: "form" }, what, value, field("Data", "effective", change.effective ?? "", { type: "date", required: true }), field("Observații", "note", change.note ?? ""));
    form.append(el("div", { class: "bar" }, button("Înregistrez modificarea", async () => {
      await book(change.id ? "PUT" : "POST", change.id ? `/fiscal-changes/${change.id}` : "/fiscal-changes", values(form));
      delete form.dataset.dirty;
      await done("Modificarea a fost înregistrată și setările societății au fost actualizate");
    }, { class: "main" }), button("_Renunț", () => editor.replaceChildren())));
    editor.replaceChildren(form);
  };
  const chosen = (work) => () => (selected ? work(selected) : say("Selectați o operațiune", true));
  holder.replaceChildren(el("h2", {}, "Operațiuni cu privire la impozit și TVA"),
    el("p", { class: "note" }, "„D700” face declarația de mențiuni pentru operațiunea selectată. Se depune din SPV, în 15 zile."),
    el("div", { class: "bar" }, button("Adaug", () => edit({})), button("Modific", chosen(edit)),
      button("Șterg", chosen(async (change) => {
        if (!await ask("Ștergeți operațiunea? Dacă nu mai rămâne alta de același fel, setarea societății nu se schimbă.")) return;
        await book("DELETE", `/fiscal-changes/${change.id}`);
        await done("Operațiunea a fost ștearsă");
      })), button("D700", chosen(async (change) => editor.replaceChildren(...await declaration700(change, editor))))),
    editor,
    grid([{ title: "Tip operațiune", show: (r) => changeKinds[r.kind] },
      { title: "Data", show: (r) => r.effective.split("-").reverse().join("."), sort: (r) => r.effective },
      { title: "Valoare", show: (r) => changeValues[r.kind].find(([key]) => key === r.value)?.[1] ?? r.value }, { title: "Observații", show: (r) => r.note }], rows, { remember: (r) => { selected = r; } }));
  edit({});
}

/** What declaration 700 asks beyond the recorded change. */
async function declaration700(change, editor) {
  const path = `/fiscal-changes/${change.id}/d700`;
  const { reasons } = await book("GET", path);
  const year = Number(change.effective.slice(0, 4));
  const form = el("form", { class: "form" },
    choice("Situația", "reason", reasons, reasons[0][0]),
    field("Data cererii", "date", new Date().toLocaleDateString("en-CA"), { type: "date" }),
    ...(change.kind === "tax" ? [choice("Perioada impozitului pe profit", "profit_period", [["02", "Trimestrial"], ["04", "Anual"], ["05", "Anual, cu plăți anticipate"]], "02")] : [
      field("Cifra de afaceri din", "from", `${year - 1}-01-01`, { type: "date" }), field("până la", "to", `${year - 1}-12-31`, { type: "date" }),
      field("Cifra de afaceri (lei)", "turnover", "", { inputmode: "numeric" }),
      ...(change.kind === "vat" ? [field("Cifra de afaceri a anului în curs (pentru 1.34)", "turnover_now", "", { inputmode: "numeric" }), field("Data depășirii plafonului sau a achiziției intracomunitare", "event", "", { type: "date" })] : [])]));
  const input = (name) => form.querySelector(`[name="${name}"]`);
  const asked = () => {
    const v = values(form);
    const whole = (text) => (text ? Number(typed(text)) : null);
    return { reason: v.reason, date: v.date || null, from: v.from || null, to: v.to || null, event: v.event || null,
      turnover: whole(v.turnover), turnover_now: whole(v.turnover_now), profit_period: v.profit_period ?? "" };
  };
  const file = () => book("POST", path, asked());
  form.append(el("div", { class: "bar" }, ...declarationButtons(file, { class: "main", pdf: "Generare PDF 700", xml: false, form: () => [`${path}/form`, asked()] }),
    ...(input("turnover") ? [button("Calculez din jurnalul de vânzări", async () => {
      const v = values(form);
      input("turnover").value = String((await book("GET", `${path}${query({ from: v.from, to: v.to })}`)).turnover ?? "");
      if (input("turnover_now")) input("turnover_now").value = String((await book("GET", `${path}${query({ from: `${year}-01-01`, to: v.date })}`)).turnover ?? "");
    })] : []), button("_Renunț", () => editor.replaceChildren())));
  return [el("h2", {}, "Declarația 700, declarație de mențiuni"), form];
}

async function companyInfo(root) {
  const holder = el("div");
  const o = app.options;
  const s = app.settings;
  // The tax regime belongs to the closing of the month; without that right the box is left out.
  const tax = await book("GET", "/tax/settings").catch(() => null);
  const group = (legend, ...content) => el("fieldset", {}, el("legend", {}, legend), ...content);
  const form = el("form", { class: "form" },
    choice("Tip contabilitate", "accounting_type", accountingTypes, o.accounting_type),
    choice("Perioada fiscală TVA", "vat_mode", [["monthly", "Lunar"], ["quarterly", "Trimestrial"], ["none", "Neplătitor"]], s.vat),
    check("TVA colectată la încasare", "cash_vat", o.cash_vat),
    ...(tax ? [check("Impozit pe venit (microîntreprindere)", "micro", tax.regime === "micro")] : []),
    choice("Metoda de descărcare din stoc", "stock_method", [["fifo", "FIFO"], ["lifo", "LIFO"], ["average", "Cost mediu ponderat"], ["manual", "Manuală"], ["intermittent", "Inventar intermitent"]], s.stock_method),
    choice("Casa de marcat", "cash_register", cashRegisters.map((c) => [c, c || "Fără"]), o.cash_register),
    group("Sediul social (județul, localitatea și strada sunt în Configurare societăți)",
      field("Sector", "sector", o.sector), field("Cod poștal", "postal_code", o.postal_code), field("Telefon", "phone", o.phone), field("Email", "email", o.email)),
    // The twelve fields of the reference program, in its order.
    group("Domiciliu fiscal (gol: cel de la sediul social)",
      ...[["fiscal_city", "Localitate"], ["fiscal_county", "Județ"], ["fiscal_sector", "Sector"], ["fiscal_street", "Strada"], ["fiscal_number", "Nr."],
        ["fiscal_postal_code", "Cod poștal"], ["fiscal_block", "Bl."], ["fiscal_staircase", "Sc."], ["fiscal_floor", "Et."], ["fiscal_apartment", "Ap."],
        ["fiscal_phone", "Telefon"], ["fiscal_email", "Email"]].flatMap(([key, label]) => [...(["fiscal_postal_code", "fiscal_phone"].includes(key) ? [newLine()] : []), field(label, key, o[key])]),
      field("Adresa", "fiscal_address", o.fiscal_address)),
    el("div", { class: "bar" }, button("Deschid operațiunile D700, impozit și TVA", () => fiscalChanges(holder)), button("_Salvez", async () => {
      const { vat_mode: vat, stock_method, micro, ...rest } = values(form);
      if (vat !== s.vat || stock_method !== s.stock_method) await book("PUT", "/settings", { ...app.settings, vat, stock_method });
      if (tax && micro !== (tax.regime === "micro")) await book("PUT", "/tax/settings", { ...tax, regime: micro ? "micro" : "profit" });
      const before = o.accounting_type;
      await saveOptions(rest);
      await open("companyInfo");
      say("Informațiile au fost salvate");
      // The chart follows the accounting type.
      if (rest.accounting_type !== before && (await ask("Actualizați acum planul de conturi după tipul de contabilitate?", true))) await updateChart();
    }, { class: "main" })));
  show(root, "Informații generale",
    el("p", { class: "note" }, "Societățile comerciale au planul din OMFP 1802/2014, persoanele juridice fără scop patrimonial pe cel din OMFP 3103/2017. Pentru instituțiile financiare și brokeri rămâne planul societăților comerciale."), form, holder);
}

const accountFields = [
  ["Furnizori și clienți", [["suppliers", "Furnizori"], ["asset_suppliers", "Furnizori de imobilizări"], ["other_creditors", "Creditori diverși"], ["notes_payable", "Efecte de plătit"],
    ["customers", "Clienți"], ["other_debtors", "Debitori diverși"], ["notes_receivable", "Efecte de primit"]]],
  ["Cheltuieli și mărfuri", [["goods", "Mărfuri"], ["taxes", "Cheltuieli cu TVA nedeductibil"], ["profit_tax", "Cheltuieli cu impozitul pe profit"], ["income_tax", "Cheltuieli cu impozitul pe venit"], ["protocol", "Cheltuieli de protocol"], ["donations", "Cheltuieli cu sponsorizări"],
    ["exchange_loss", "Cheltuieli din diferențe de curs"], ["exchange_gain", "Venituri din diferențe de curs"]]],
  ["Impozite de plată", [["profit_tax_payable", "Impozit pe profit"], ["income_tax_payable", "Impozit pe venit"]]],
  ["TVA (conturile din plan sau analitice ale lor)", [["vat_payable", "TVA de plată"], ["vat_recoverable", "TVA de recuperat"], ["vat_deferred_paid", "TVA neexigibilă la plată"],
    ["vat_deferred_collected", "TVA neexigibilă la încasare"], ["vat_deductible", "TVA deductibilă"], ["vat_collected", "TVA colectată"]]],
  ["Casă, bancă și deconturi", [["cash", "Casa"], ["cash_currency", "Casa în valută"], ["bank_1", "Banca 1"], ["bank_2", "Banca 2"], ["bank_3", "Banca 3"], ["bank_currency", "Banca în valută 1"],
    ["bank_currency_2", "Banca în valută 2"], ["bank_currency_3", "Banca în valută 3"], ["advances_1", "Deconturi 1"], ["advances_2", "Deconturi 2"], ["advances_3", "Deconturi 3"],
    ["advances_currency_1", "Deconturi în valută 1"], ["advances_currency_2", "Deconturi în valută 2"], ["advances_currency_3", "Deconturi în valută 3"]]],
];

/** The accounts that start a line of their own. */
const families = ["customers", "bank_1", "bank_currency", "advances_1", "advances_currency_1"];

async function autoAccounts(root) {
  const form = el("form", { class: "form" },
    ...accountFields.map(([legend, fields]) => el("fieldset", {}, el("legend", {}, legend),
      // A family of accounts has a line of its own.
      ...fields.flatMap(([key, label]) => [...(families.includes(key) ? [newLine()] : []), field(label, key, app.auto[key], { list: "account-list" })]))),
    el("div", { class: "bar" }, button("_Salvez", async () => {
      await book("PUT", "/auto-accounts", values(form));
      await refresh();
      await open("autoAccounts");
      say("Conturile automate au fost salvate");
    }, { class: "main" })));
  // The accounts that the program uses on its own and that are not chosen here.
  const fixed = [["Clasa cheltuieli", "6"], ["Clasa venituri", "7"],
    ["TVA neexigibilă (Gestiuni și Tipuri de articole)", "4428"], ["TVA neexigibilă mărfuri", "4428.M"], ["Închiderea cheltuielilor și veniturilor (Setări diverse)", app.settings.result_account]];
  form.append(el("details", {}, el("summary", {}, "Conturi fixate de program"), table(["Folosire", "Cont"], fixed)));
  show(root, "Conturi automate",
    el("p", { class: "note" }, el("strong", { class: "bad" }, "Nu modificați conturile fără să cunoașteți efectul lor."), " Conturile Furnizori și Clienți dau analiticele partenerilor noi. Cele de casă, bancă și deconturi apar în registre. Contul de TVA nedeductibil se folosește la autofacturi, cele de efecte la cecuri, cele de curs la diferențele de curs, cele de impozit, protocol și sponsorizări la calculul impozitului, contul de creditori diverși la TVA din vamă, cele de TVA la jurnale și declarații. Furnizori de imobilizări, Debitori diverși și Mărfuri doar se păstrează aici: programul nu le folosește singur."), form);
}

/** The further options by subject; "Filiale" and "Module" have a group of their own. */
const options = [
  ["Explicații", [["partner_in_explanation", "Includ denumirea furnizorului în explicație pentru intrări"],
    ["item_in_explanation", "Includ denumirea articolului în explicație pentru intrări"],
    ["partner_in_explanation_out", "Includ denumirea clientului în explicație pentru ieșiri"],
    ["item_in_explanation_out", "Includ denumirea articolului în explicație pentru ieșiri"]]],
  ["Vânzări și rapoarte", [["due_working_days", "Elimin sâmbetele și duminicile din calculul scadențelor"],
    ["prices_from_gross", "Sumele din Ieșiri pornesc de la prețul cu TVA"],
    ["last_sale_price", "În Ieșiri, ultimul preț de vânzare la clientul curent"],
    ["print_time", "Data și ora tipăririi pe rapoarte"]]],
  ["Stocuri", [["stock_entries_on_operation_date", "Descărcarea din stoc se înregistrează la data operației"],
    ["transfer_entries", "Se înregistrează și transferurile între gestiuni"],
    ["forbid_negative_stock", "Nu permit validarea când stocul devine negativ"],
    ["items_with_movement", "În liste, numai articolele cu rulaj în gestiunea aleasă"],
    ["lot_tracking", "Urmărire pe loturi / garanții"]]],
  ["Producție", [["long_production", "Producție cu ciclu mai lung de o lună"],
    ["variable_production", "Producție variabilă"]]],
];

/** The settings screen keeps its first form and gets the further options under it. */
export function extendSettings() {
  const first = screens.settings;
  screens.settings = async (root) => {
    await first(root);
    const o = app.options;
    const ticks = (list) => list.map(([key, label]) => check(label, key, o[key]));
    const group = (title, props, ...content) => el("fieldset", props, el("legend", {}, title), ...content);
    const [explanations, sales, stocks, production] = options.map(([title, list]) => group(title, {}, ...ticks(list)));
    const form = el("form", { class: "form options" },
      explanations, sales, stocks,
      group("Filiale", { class: "branches" }, check("Societatea are filiale / puncte de lucru", "has_branches", o.has_branches),
        field("Indice de filială (cel mult 2 caractere)", "branch_index", o.branch_index, { maxlength: 2 }),
        el("span", { class: "applies" }, el("span", {}, "Indicele se aplică la:"),
          ...ticks([["branch_suppliers", "Furnizori"], ["branch_customers", "Clienți"], ["branch_warehouses", "Gestiuni"], ["branch_items", "Articole"]]))),
      // Two short groups side by side; what the second one switches off is said before its ticks.
      el("div", { class: "together" }, production, group("Module", {},
        el("p", { class: "note" }, "Fără stocuri dispar din meniu Agenți, Articole, operațiile cu stocuri și situațiile lor. Numai cu stocuri rămân inactive Articole contabile, State salarii, Imobilizări, Fișe conturi, Balanțe, Carte mare, Registru inventar și Bilanț."),
        ...ticks([["disable_stock", "Dezactivez ecranele de stocuri pentru această societate"],
          ["disable_accounting", "Folosesc numai modulul de stocuri (ascund ecranele de contabilitate)"]]))),
      el("div", { class: "bar" }, button("Salvez alte opțiuni", async () => {
        const read = values(form);
        await saveOptions({ ...read, branch_index: read.branch_index.toUpperCase() });
        await open("settings");
        say("Opțiunile au fost salvate");
      }, { class: "main" })));
    root.append(el("h2", {}, "Alte opțiuni"), form);
  };
}

/** Two general prices, the prices of customers and groups, and the customers' own codes. */
export async function editExtras(item, holder) {
  const [extras, customers, groups] = await Promise.all([`/items/${item.id}/extras`, "/customers", "/groups/customers"].map((path) => book("GET", path)));
  const form = el("form", { class: "form" });
  const prices = el("fieldset", {}, el("legend", {}, "Prețuri de vânzare fără TVA (gol la client și grupă: al doilea preț general)"));
  const codes = el("fieldset", {}, el("legend", {}, "Codurile articolului la clienți"));
  const addPrice = (p = {}) => {
    const line = el("div", { class: "bar price" }, lookup("Client", "partner", customers, p.partner), lookup("Grupa de clienți", "group", groups, p.group),
      field("Preț", "price", p.price ? short(p.price, 2) : "", { inputmode: "decimal" }), button("Elimin prețul", () => line.remove()));
    prices.append(line);
  };
  const addCode = (c = {}) => {
    const line = el("div", { class: "bar code" }, must(lookup("Client", "partner", customers, c.partner)), field("Cod la client", "code", c.code ?? ""), button("Elimin codul", () => line.remove()));
    codes.append(line);
  };
  extras.prices.forEach(addPrice);
  extras.codes.forEach(addCode);
  form.append(prices, codes, el("div", { class: "bar" },
    button("Preț nou", () => addPrice()), button("Cod nou", () => addCode()),
    button("_Salvez", async () => {
      await book("PUT", `/items/${item.id}/extras`, {
        prices: [...prices.querySelectorAll(".price")].map(values).map((v) => ({ partner: idOrNull(v.partner), group: idOrNull(v.group), price: typed(v.price) })),
        codes: [...codes.querySelectorAll(".code")].map(values).map((v) => ({ partner: Number(v.partner), code: v.code })),
      });
      holder.replaceChildren();
      say("Prețurile și codurile au fost salvate");
    }, { class: "main" }),
    button("_Renunț", () => holder.replaceChildren())));
  holder.replaceChildren(el("h2", {}, `Prețuri și coduri: ${item.name}`), form);
}

export function vatChange(types, groups, holder) {
  const form = el("form", { class: "form" },
    el("p", { class: "note wide" }, "Schimbați cota după ce ați închis stocurile lunii în care era valabilă cea veche."),
    field("TVA actual (gol: toate)", "from", "19", { inputmode: "decimal" }),
    field("TVA nou", "to", "21", { inputmode: "decimal", required: true }),
    choice("Ce preț rămâne", "keep", [["gross", "Prețul cu TVA"], ["net", "Prețul fără TVA"]], "gross"),
    choice("Tipul", "item_type", [["", "Toate"], ...types.map((t) => [t.code, `${t.code} ${t.name}`])], ""),
    groups.length ? lookup("Grupa", "group", groups, "") : null);
  form.append(el("div", { class: "bar" }, button("Schimb cota", async () => {
    const v = values(form);
    if (!v.to) return say("Completați cota nouă", true);
    const count = await book("POST", "/items/vat", { from: v.from || null, to: v.to, keep_gross: v.keep === "gross", item_type: v.item_type || null, group: idOrNull(v.group) });
    await open("items");
    say(`Cota a fost schimbată la ${count} articole`);
  }, { class: "main" }), button("_Renunț", () => holder.replaceChildren())));
  holder.replaceChildren(el("h2", {}, "Schimbarea cotei de TVA"), form);
}

const documentTypes = [["purchase", "Factură de intrare (NIR)"], ["purchase_currency", "Factură de intrare în valută (NIR)"], ["asset", "Imobilizări"],
  ["transfer", "Notă de transfer"], ["consumption", "Bon de consum"], ["production", "Bon de predare / primire"], ["sale", "Factură de ieșire"], ["delivery", "Aviz de expediție"],
  ["sale_currency", "Factură de ieșire în valută"], ["receipt", "Chitanță"], ["payment_order", "Dispoziție de plată"], ["collection_order", "Dispoziție de încasare"],
  ["special", "Operații speciale cu stocuri"], ["count", "Inventar - diferențe"], ["use", "Dare în folosință ob. inv."], ["scrap", "Casare ob. inv."],
  ["price", "Schimbare preț de vânzare"], ["payroll", "State salarii"]];
const typeName = (kind) => documentTypes.find(([key]) => key === kind)?.[1] ?? kind;
/** The second one goes on from the document entered last. */
const numberingModes = ["Cel mai mare număr + 1", "Ultimul număr introdus + 1"];
/** The usual way of a kind, as `usual_mode` of the core; a range without one counts as the first. */
const usualMode = (kind) => numberingModes[["sale", "sale_currency", "delivery", "receipt"].includes(kind) ? 1 : 0];

async function numbering(root) {
  const [all, marked] = await Promise.all([book("GET", "/number-ranges"), book("GET", "/number-kinds")]);
  const working = Number(newDate().slice(0, 4));
  const year = (app.numberingYear ??= working);
  const kind = (app.numberingKind ??= documentTypes[0][0]);
  const ofYear = all.filter((r) => r.year === year);
  const years = [...new Set([...all.map((r) => r.year), year, working])].sort((a, b) => b - a);
  let selected = null;
  const holder = el("div");
  const edit = (range) => {
    const form = el("form", { class: "form" },
      choice("Document", "kind", documentTypes, range.kind ?? app.numberingKind),
      field("An", "year", range.year ?? year, { type: "number", min: 1900, max: 9999, required: true }),
      field("Primul număr", "first", range.first ?? "", { placeholder: "ex. AA00001", required: true }),
      field("Ultimul număr", "last", range.last ?? "", { placeholder: "ex. AA99999", required: true }),
      field("Utilizator (gol: toți)", "user", range.user ?? ""),
      choice("Mod numerotare", "mode", [...new Set([...numberingModes, range.mode].filter(Boolean))].map((m) => [m, m]), range.id ? range.mode || numberingModes[0] : usualMode(range.kind ?? app.numberingKind)));
    // A new range follows its document until the way is chosen by hand.
    const mode = form.querySelector("[name=mode]");
    let chosenMode = Boolean(range.id);
    mode.addEventListener("change", () => { chosenMode = true; });
    form.querySelector("[name=kind]").addEventListener("change", (e) => { if (!chosenMode) mode.value = usualMode(e.target.value); });
    form.append(el("div", { class: "bar" }, button("_Salvez", async () => {
      const v = values(form);
      await book(range.id ? "PUT" : "POST", range.id ? `/number-ranges/${range.id}` : "/number-ranges", { ...v, year: Number(v.year) });
      app.numberingYear = Number(v.year);
      app.numberingKind = v.kind;
      await open("numbering");
      say("Plaja a fost salvată");
    }, { class: "main" }), button("_Renunț", () => holder.replaceChildren())));
    holder.replaceChildren(form);
    form.querySelector("[name=first]").focus();
  };
  const chosen = (work) => () => (selected ? work(selected) : say("Selectați o plajă", true));
  const mark = async (kinds, on) => {
    await book("PUT", "/number-kinds", { kinds, marked: on });
    await open("numbering");
  };
  const markAll = (on) => mark(documentTypes.map(([key]) => key), on);
  // The documents at the left choose whose numbers stand at the right, as in the reference program.
  const right = el("div", { class: "ranges" });
  const list = (of) => {
    selected = null;
    app.numberingKind = of;
    right.replaceChildren(grid([{ title: "An", num: true, show: (r) => String(r.year) }, { title: "Primul număr", show: (r) => r.first },
      { title: "Ultimul număr", show: (r) => r.last }, { title: "Utilizator", show: (r) => r.user }, { title: "Mod numerotare", show: (r) => r.mode }],
    ofYear.filter((r) => r.kind === of), { remember: (r) => { selected = r; } }));
  };
  const kinds = grid([{ title: "Document", show: ([, label]) => label },
    { title: "În decizie", tip: () => "Apare în decizia de numerotare", show: ([key, label]) => el("input", { type: "checkbox", "aria-label": `În decizie: ${label}`, checked: marked.includes(key),
      onchange: guarded((e) => mark([key], e.target.checked)) }) }],
  documentTypes, { aside: true, selected: ([key]) => key === kind, remember: ([key]) => list(key) });
  kinds.querySelectorAll("th")[1].title = "Bifa pune plajele documentului în decizia de numerotare";
  list(kind);
  show(root, "Numere și serii",
    el("div", { class: "narrow" }, choice("An", "view_year", years.map((y) => [String(y), String(y)]), String(year))),
    el("div", { class: "bar" },
      button("_Adaug", () => edit({})),
      button("_Modific", chosen(edit)),
      button("_Șterg", chosen(async (r) => {
        if (!(await ask(`Ștergeți plaja ${r.first} - ${r.last}?`))) return;
        await book("DELETE", `/number-ranges/${r.id}`);
        await open("numbering");
      })),
      button("Decizia de numerotare", () => decision(root, ofYear.filter((r) => r.marked), year)),
      button("Bifez tot", () => markAll(true)), button("Debifez tot", () => markAll(false)),
      button("Actualizare din documente", async () => {
        const made = await book("POST", "/number-ranges/generate", { year });
        await open("numbering");
        say(`Plaje adăugate: ${made}`);
      })),
    holder, el("div", { class: "sided numbering" }, kinds, right));
  root.querySelector("[name=view_year]").addEventListener("change", guarded((e) => {
    app.numberingYear = Number(e.target.value);
    return open("numbering");
  }));
}

/** The decision that sets the numbering of the documents, ready to print and sign
 * (OMFP 2634/2015, annex 1, point 24). */
function decision(root, ranges, year) {
  if (!ranges.length) return say("Bifați întâi documentele care au plaje și intră în decizie", true);
  const signers = el("div", { class: "bar" },
    field("Nr. decizie", "number", ""), field("Data deciziei", "date", "", { type: "date" }),
    field("Funcția celui care semnează", "first_title", "Responsabil de organizarea și conducerea contabilității"),
    field("Responsabil cu contabilitatea", "accounting", ""),
    field("Funcția celui desemnat", "second_title", "Responsabil numerotare documente"),
    field("Responsabil cu numerotarea", "numbering", ""));
  const sheet = el("article", { class: "decision" });
  const draw = () => {
    const v = values(signers);
    const blank = "........................";
    const signature = (title, name) => el("p", {}, `${title}: ${name || blank}   Semnătura: ${blank}`);
    sheet.replaceChildren(
      el("p", {}, `${app.firm.name}, cod fiscal ${app.firm.tax_code}${app.firm.trade_register ? `, ${app.firm.trade_register}` : ""}`),
      el("p", {}, `Nr. ${v.number || "______"} / ${v.date ? roDate(v.date) : "____________"}`),
      el("h2", {}, `Decizie privind numerotarea documentelor financiar-contabile, anul ${year}`),
      el("p", {}, "În temeiul pct. 24 din anexa nr. 1 la OMFP nr. 2634/2015 privind documentele financiar-contabile, se decide:"),
      el("p", {}, `Art. 1. ${v.numbering || blank} are atribuția de a aloca și de a gestiona numerele documentelor financiar-contabile.`),
      el("p", {}, `Art. 2. În anul ${year}, documentele de mai jos se numerotează în ordine, începând cu primul număr arătat.`),
      el("table", {}, el("thead", {}, el("tr", {}, ...["Document", "Primul număr", "Ultimul număr", "Utilizator"].map((t) => el("th", {}, t)))),
        el("tbody", {}, ...ranges.map((r) => el("tr", {}, ...[typeName(r.kind), r.first, r.last, r.user || "toți"].map((c) => el("td", {}, c)))))),
      el("p", {}, "Art. 3. Numerele se dau secvențial, fără repetare și fără omisiuni."),
      signature(v.first_title, v.accounting),
      signature(v.second_title, v.numbering));
  };
  signers.addEventListener("input", draw);
  draw();
  show(root, "Decizia de numerotare",
    el("div", { class: "bar" }, button("_Tipărire", () => print()), button("Înapoi", () => open("numbering"))), signers, sheet);
}

export const companyScreens = { companyInfo, autoAccounts, numbering };
