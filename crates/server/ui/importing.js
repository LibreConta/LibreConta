// "Import date": choose a destination and the files, look at what would happen, import, and
// take an import back. Also the XML export in the same layout.
import { api } from "./auth.js";
import { panel } from "./panel.js";
import { app, ask, book, button, check, choice, el, field, flag, grid, idOrNull, ifAny, localTime, lookup, open, query, refresh, saveFile, say, show, text, values } from "./ui.js";

const kinds = [["suppliers", "Furnizori"], ["customers", "Clienți"], ["items", "Articole"], ["invoices", "Facturi (XML sau tabel)"], ["orders", "Comenzi (XML)"],
  ["receipts", "Încasări"], ["payments", "Plăți"], ["entries", "Articole contabile"]];
const kindName = (key) => kinds.find(([k]) => k === key)?.[1] ?? key;
const outcomes = { added: "Adăugat", updated: "Actualizat", skipped: "Ignorat", failed: "Eroare" };
const fieldNames = { cod: "Cod", denumire: "Denumire", codfiscal: "Cod fiscal", regcom: "Nr. reg. com.", tara: "Țara", judet: "Județ", localitate: "Localitate", adresa: "Adresa",
  contbanca: "Cont bancar", banca: "Banca", tel: "Telefon", email: "Email", informatii: "Informații", guidcod: "Cod extern", discount: "Discount", codnc: "Cod NC", codcpv: "Cod CPV", plu: "Cod PLU",
  um: "UM", tip: "Tip", tva: "TVA %", pret: "Preț fără TVA", prettva: "Preț cu TVA", pret2: "Preț 2 fără TVA", pret2tva: "Preț 2 cu TVA", greutate: "Greutate netă", greutateb: "Greutate brută", grupa: "Grupa", codbare: "Cod bare", data: "Data", numar: "Număr document", suma: "Suma",
  cont: "Cont de trezorerie", contclient: "Cont client", contfurnizor: "Cont furnizor", explicatie: "Explicație", facturaid: "ID factură", facturanumar: "Număr factură", moneda: "Moneda",
  debit: "Cont debit", credit: "Cont credit", nrdoc: "NR. DOC (documentul plătit)",
  furnizornume: "Furnizor", furnizorcif: "Codul fiscal al furnizorului", clientnume: "Client", clientcif: "Codul fiscal al clientului", clienttara: "Țara clientului", clientjudet: "Județul clientului",
  clientlocalitate: "Localitatea clientului", clientadresa: "Adresa clientului", clientmail: "Email client", facturascadenta: "Scadența", facturadata: "Data facturii", facturamoneda: "Moneda",
  descriere: "Denumire articol / serviciu", codarticolclient: "Cod articol la client", codarticolfurnizor: "Cod articol la furnizor", cantitate: "Cantitate", proctva: "Cota TVA %", valoare: "Valoare fără TVA",
  total: "Total cu TVA", gestiune: "Gestiune", facturatip: "Tipul documentului", facturainformatiisuplimentare: "Informații suplimentare ale facturii",
  informatiisuplimentare: "Informații suplimentare ale liniei", activitate: "Activitate" };
// The names of the files that the program looks for, in the order in which they depend on each other.
const patterns = [[/^FUR/i, "suppliers"], [/^CLI/i, "customers"], [/^ART/i, "items"], [/^F_/i, "invoices"], [/^C_/i, "orders"],
  [/^I_/i, "receipts"], [/^P_/i, "payments"]];
const patternKind = (name) => patterns.find(([pattern]) => pattern.test(name))?.[1];
const readable = /\.(xml|xlsx|xls|dbf|csv|txt)$/i;
// What tells a record that is there already, the usual choice first.
const everything = ["none", "Nimic (importă tot)"];
const byNumber = [["number_date", "Nr. + data"], ["number", "Număr"], everything];
const byMoney = [["number_date", "Nr. + data"], everything];
const byPartner = [["tax_code", "Cod fiscal"], ["name", "Denumire"], ["code", "Cod"], everything];
const syncs = { suppliers: byPartner, customers: byPartner, items: [["name", "Denumire"], ["barcode", "Cod bare"], ["code", "Cod"], everything],
  invoices: byNumber, orders: byNumber, receipts: byMoney, payments: byMoney, entries: byMoney };
const nomenclatures = ["suppliers", "customers", "items"];
/** Partners take what a file says about them unless the user unticks it; items do not. */
const settingsOf = (kind) => ({ kind, sync: syncs[kind]?.[0][0] ?? "", update: ["suppliers", "customers"].includes(kind) && Boolean(app.user.admin || app.user.rights?.modify) });

/** The results of one file; a money row can choose the invoice that it settles. */
function resultGrid(report, links) {
  const link = (r) => {
    if (!r.candidates?.length) return "";
    if (!links) return r.candidates.find((c) => c.chosen)?.label ?? "";
    const chosen = links[r.row] ?? r.candidates.find((c) => c.chosen)?.id ?? 0;
    return el("select", { "aria-label": `Factura pentru rândul ${r.row}`, onchange: (e) => { links[r.row] = Number(e.target.value); } },
      el("option", { value: "0", selected: chosen === 0 }, "Fără legătură"),
      ...r.candidates.map((c) => el("option", { value: String(c.id), selected: chosen === c.id }, c.label)));
  };
  const table = grid([{ title: "Rând", num: true, show: (r) => r.row }, text("Înregistrare", "label"), { title: "Rezultat", show: (r) => outcomes[r.outcome] }, text("Mesaj", "message"),
    ...(report.rows.some((r) => r.candidates?.length) ? [{ title: "Factura", show: link }] : [])],
    report.rows, { rowClass: (r) => (r.outcome === "failed" ? "direct" : "") });
  const count = (key) => report.rows.filter((r) => r.outcome === key).length;
  return el("div", {}, ...(report.notes ?? []).map((note) => el("p", { class: "note" }, note)),
    el("p", { class: "note" }, Object.entries(outcomes).map(([key, label]) => `${label}: ${count(key)}`).join(" | ")), table);
}

const shownResults = (results, editable) => results.flatMap((r) => [
  ...(results.length > 1 ? [el("h3", {}, `${r.name}${r.kind ? `: ${kindName(r.kind)}` : ""}`)] : []),
  r.error ? el("p", { class: "bad" }, `${r.name}: ${r.error}`) : resultGrid(r.report, editable ? r.links : null),
]);

/** The destination that another screen asked for, before this one opens. */
export async function importInto(kind) {
  // From the screen of the articles a file also brings their new names, units and prices.
  app.imports = { kind, update: kind === "items" };
  await open("importData");
}

async function importData(root) {
  const state = (app.imports ??= { kind: "auto" });
  const [batches, warehouses] = await Promise.all(["/imports", "/warehouses"].map((path) => book("GET", path)));
  // A user without the screen of activities imports without choosing one.
  const activities = await book("GET", "/groups/activities").catch(() => []);
  const base = `/api/companies/${app.firm.code}`;
  const result = el("div");
  const mapping = el("fieldset", {}, el("legend", {}, "Coloanele fișierului"));
  mapping.hidden = true;
  const accept = ".xml,.xlsx,.xls,.dbf,.csv,.txt";
  const file = el("input", { type: "file", name: "file", accept, multiple: true, "aria-label": "Fișier sursă", class: "sr" });
  const place = el("input", { readonly: true, name: "place", placeholder: "Alegeți folderul sau fișierele" });
  let folderFiles = [];
  const links = new Map();
  const chosenFiles = el("div");
  const settings = new Map();
  /** What the user chose for one file; another destination starts from its own defaults. */
  const settingsFor = ({ name, kind }) => {
    const own = state.update && kind === "items" && Boolean(app.user.admin || app.user.rights?.modify) && { sync: "code", update: true };
    if (settings.get(name)?.kind !== kind) settings.set(name, { ...settingsOf(kind), ...own });
    return settings.get(name);
  };
  const folder = () => {
    const picker = el("input", { type: "file", webkitdirectory: true });
    picker.addEventListener("change", () => {
      // Only the files of the folder itself, not of the folders in it, as in the reference program.
      folderFiles = [...picker.files].filter((f) => f.webkitRelativePath.split("/").length === 2);
      file.value = "";
      changed();
      if (!all().length) say("Folderul nu are fișiere care se pot citi (XML, DBF, XLSX, XLS, CSV, TXT)", true);
    });
    picker.click();
  };
  // What a file does not say; most files need nothing of it.
  const rare = el("details", { class: "wide" }, el("summary", {}, "Setări pentru fișierele care nu spun tot"), el("div", { class: "form" },
    field("Cont implicit intrări", "purchase_account", "628", { list: "account-list" }),
    field("Cont implicit ieșiri", "sale_account", "707", { list: "account-list" }),
    field("Curs valutar (pentru facturi fără curs în ziua lor)", "rate", "", { inputmode: "decimal" }),
    lookup("Gestiunea implicită", "warehouse", warehouses, null),
    choice("Cota TVA (platforme, dacă fișierul nu o arată)", "platform_vat", [["", "Alegeți"], ["21", "21%"], ["11", "11%"], ["19", "19%"], ["9", "9%"], ["5", "5%"], ["0", "0% (fără TVA)"]], ""),
    field("Data documentelor (platforme, fișier fără dată)", "platform_date", "", { type: "date" }),
    choice("Separator (CSV, TXT)", "separator", [["", "Automat"], [";", "Punct și virgulă"], [",", "Virgulă"], ["\t", "Tab"], ["|", "Bară verticală"]], ""),
    check("Prima linie conține denumirile coloanelor", "headings", true)));
  const form = el("form", { class: "form sources" },
    el("label", { class: "place" }, "Cale import date", place),
    button("Folder...", folder, { title: "Alegeți un folder" }), button("Fișiere...", () => file.click()), file,
    choice("Destinație", "kind", [["auto", "După numele fișierului (F_, C_, I_, P_, FUR, CLI, ART)"], ...kinds], state.kind),
    el("p", { class: "note wide accepted" }, "Se citesc fișiere XML, XLSX, XLS, DBF, CSV și TXT. La un fișier cu un singur tabel alegeți coloanele în „Setări pentru fișierele care nu spun tot”. Lămuriri: Ajutor, pagina „Import din fișiere XML, DBF, CSV”."),
    rare, mapping);
  const input = (name) => form.querySelector(`[name=${name}]`);
  input("kind").title = "După nume: fișierul începe cu F_ (facturi), C_ (comenzi), I_ (încasări), P_ (plăți), FUR (furnizori), CLI (clienți) sau ART (articole)";
  // Nothing typed here is a record: leaving must not ask, and must never run the import.
  form.addEventListener("input", (event) => event.stopPropagation());
  const all = () => (file.files.length ? [...file.files] : folderFiles).filter((f) => readable.test(f.name));
  const kindOfFile = (name) => (input("kind").value === "auto" ? patternKind(name) : input("kind").value);
  /** The files with their destinations, in the order in which they depend on each other. */
  const ordered = () => {
    const rank = (k) => patterns.findIndex(([, own]) => own === k);
    return all().map((f) => ({ file: f, name: f.name, kind: kindOfFile(f.name) })).sort((a, b) => rank(a.kind) - rank(b.kind) || a.name.localeCompare(b.name));
  };
  const chosen = () => {
    const list = ordered();
    if (!list.length) say("Alegeți fișierul", true);
    return list;
  };
  const imported = (item) => batches.some((b) => b.kind === item.kind && b.file === item.name);
  const url = (path, item) => {
    const v = values(form);
    const own = settingsFor(item);
    const options = {
      sync: own.sync, update_existing: own.update, activity: idOrNull(own.activity ?? ""), rate: v.rate ? v.rate.replace(",", ".") : null, purchase_account: v.purchase_account, sale_account: v.sale_account, warehouse: idOrNull(v.warehouse),
      mapping: Object.fromEntries([...mapping.querySelectorAll("select")].map((s) => [s.dataset.column, s.value])),
      links: links.get(item.name) ?? {},
      platform_vat: v.platform_vat || null, platform_date: v.platform_date || null,
      separator: v.separator, unnamed_columns: !v.headings,
    };
    return `${base}/imports${path}${query({ kind: item.kind, file: item.name, options: JSON.stringify(options) })}`;
  };
  const each = async (path, list) => {
    const results = [];
    for (const item of list) {
      if (!item.kind) {
        results.push({ name: item.name, error: "Numele fișierului nu corespunde niciunui tip. Alegeți destinația." });
        continue;
      }
      if (!links.has(item.name)) links.set(item.name, {});
      try {
        results.push({ ...item, report: await api("POST", url(path, item), item.file), links: links.get(item.name) });
      } catch (error) {
        results.push({ ...item, error: error.message });
      }
    }
    return results;
  };
  // Table columns are matched to fields by hand, for one table file at a time.
  const columns = async () => {
    mapping.hidden = true;
    mapping.replaceChildren(el("legend", {}, "Coloanele fișierului"));
    result.replaceChildren();
    links.clear();
    const files = all();
    if (files.length !== 1 || /\.xml$/i.test(files[0].name)) return;
    const item = { file: files[0], name: files[0].name, kind: kindOfFile(files[0].name) };
    if (!item.kind) return;
    if (item.kind === "invoices") {
      result.replaceChildren(el("p", { class: "note" }, "Tabelul are un rând pentru fiecare linie de factură. Coloanele numite ca în fișierul XML (FurnizorNume, FurnizorCIF, ClientNume, "
        + "FacturaNumar, FacturaData, Descriere, Cantitate, Pret, ProcTVA, Valoare, TVA, Total și celelalte) se potrivesc singure; altfel alegeți mai jos ce este fiecare coloană. "
        + "Rândurile cu același furnizor, client, număr și dată fac o factură. Furnizorul cu codul fiscal al societății face o ieșire, la fel și un tabel fără furnizor. "
        + "Exportul CSV de comenzi din Shopify este recunoscut și nu are nevoie de alegeri. "
        + "La fel fișierele Booking.com, Amazon, Stripe, eMAG Marketplace, Uber, Uber Eats și Bolt; când nu arată cota de TVA sau data, alegeți-le mai sus."));
    }
    const found = await api("POST", url("/columns", item), item.file);
    // In a line of an invoice "TVA" is the amount, not the rate of an article.
    const names = item.kind === "invoices" ? { ...fieldNames, tva: "Valoarea TVA", pret: "Preț unitar fără TVA" } : fieldNames;
    mapping.append(...found.columns.map((column) => {
      const select = el("select", { "data-column": column }, el("option", { value: "" }, "Nepreluat"),
        ...found.fields.map((f) => el("option", { value: f, selected: found.proposed[column] === f }, names[f] ?? f)));
      return el("label", {}, column, select);
    }));
    mapping.hidden = false;
  };
  const preview = async (list) => {
    if (list.length) result.replaceChildren(el("h2", {}, "Ce s-ar importa"), ...shownResults(await each("/preview", list), true));
  };
  const run = async (list) => {
    const wanted = [];
    for (const item of list) {
      if (!imported(item) || (await ask(`Datele din „${item.name}” au fost importate deja. Le importați din nou?`))) wanted.push(item);
    }
    if (!wanted.length) return;
    const results = await each("", wanted);
    await refresh();
    app.imports.results = results;
    await open("importData");
  };
  let selected = null;
  const validate = async (b) => {
    const count = await book("POST", `/imports/${b.id}/validation`, {});
    await open("importData");
    say(`Documente validate: ${count}`);
  };
  const undo = async (b) => {
    await book("DELETE", `/imports/${b.id}`);
    await refresh();
    await open("importData");
    say("Importul a fost anulat");
  };
  // With nothing in the table they have nothing to work on.
  const working = [button("_Vizualizare", () => preview(chosen())), button("_Import", () => run(chosen())),
    button("Validare import", () => onBatch(validate)()), button("Anulare import", () => onBatch(undo)())];
  /** One line for each file, with what tells its records apart, and one for each import made. */
  const files = () => {
    const list = ordered();
    place.value = list.length === 1 ? list[0].name : folderFiles.length ? folderFiles[0].webkitRelativePath.split("/")[0] : list.length ? `${list.length} fișiere` : "";
    const sync = (item) => {
      const own = settingsFor(item);
      if (!syncs[item.kind]) return "";
      return el("select", { "aria-label": `Sincronizare pentru ${item.name}`, onchange: (e) => { own.sync = e.target.value; } },
        ...syncs[item.kind].map(([value, label]) => el("option", { value, selected: value === own.sync }, label)));
    };
    const update = (item) => {
      const own = settingsFor(item);
      if (!nomenclatures.includes(item.kind) && !["invoices", "orders"].includes(item.kind)) return "";
      return el("input", { type: "checkbox", "aria-label": `Actualizez existentele din ${item.name}`, checked: own.update, onchange: (e) => { own.update = e.target.checked; } });
    };
    const activity = (item) => {
      const own = settingsFor(item);
      if (item.kind !== "invoices") return "";
      return el("select", { "aria-label": `Activitate pentru ${item.name}`, onchange: (e) => { own.activity = e.target.value; } },
        el("option", { value: "" }, ""), ...activities.map((a) => el("option", { value: a.id, selected: String(a.id) === own.activity }, `${a.code} ${a.name}`)));
    };
    const action = (label, work) => (item) => button(label, () => work([item]), { "aria-label": `${label} ${item.name}` });
    const only = (work) => (item) => (item.batch ? "" : work(item));
    const ofBatch = (label, work, open_ = () => true) => ({ title: label, show: (r) => (r.batch && open_(r.batch) ? button(label.split(" ")[0], () => work(r.batch), { "aria-label": `${label} ${r.name}` }) : "") });
    const fresh = list.filter((item) => !imported(item));
    const rows = [...fresh.map((item) => ({ ...item, done: false })), ...list.filter(imported).map((item) => ({ ...item, done: true })),
      ...batches.map((batch) => ({ batch, name: batch.file, kind: batch.kind, done: true }))];
    selected = null;
    for (const node of working) node.disabled = !rows.length;
    chosenFiles.replaceChildren(grid([{ title: "Destinație", show: (f) => (f.kind ? kindName(f.kind) : "Necunoscută") }, text("Fișier sursă", "name"),
      { title: "Sincronizare după", show: only(sync) }, { title: "Actualizez existentele", show: only(update) },
      ...ifAny(activities, () => ({ title: "Activitate", show: only(activity) })), { title: "Import", show: only(action("Import", run)) }, { title: "Vizualizare", show: only(action("Vizualizare", preview)) },
      flag("Importat", "done"), ofBatch("Anulare import", undo), ofBatch("Validare import", validate, (b) => b.unvalidated),
      { title: "Data", show: (r) => (r.batch ? localTime(r.batch.at) : "") }, { title: "Utilizator", show: (r) => r.batch?.user ?? "" },
      { title: "Înregistrări", num: true, show: (r) => r.batch?.records ?? "" }, { title: "Nevalidate", num: true, show: (r) => r.batch?.unvalidated || "" }],
    rows, { remember: (r) => { selected = r; } }));
  };
  const changed = async () => {
    files();
    try { await columns(); } catch (error) { say(error.message, true); }
  };
  file.addEventListener("change", () => { folderFiles = []; changed(); });
  input("kind").addEventListener("change", () => { state.kind = input("kind").value; changed(); });
  // Another layout gives other columns to match.
  for (const name of ["separator", "headings"]) input(name).addEventListener("change", () => changed());
  const onBatch = (work) => () => (selected?.batch ? work(selected.batch) : say("Selectați un import făcut", true));
  const exported = ["suppliers", "customers", "items", "invoices", "orders"];
  const exporting = () => {
    const dialog = panel("Export XML", choice("Ce exportați", "export", kinds.filter(([key]) => exported.includes(key)), "suppliers"),
      el("p", { class: "note" }, "Facturile și comenzile sunt cele din intervalul de lucru."),
      el("div", { class: "bar" }, button("Exportă", async () => {
        const kind = dialog.querySelector("select").value;
        await saveFile(`${base}/exports/${kind}${["invoices", "orders"].includes(kind) ? query({ from: app.from, to: app.to }) : ""}`);
        dialog.close();
      }, { class: "main" }), button("Renunț", () => dialog.close())));
  };

  files();
  show(root, "Import date", form, chosenFiles, result,
    el("div", { class: "bar" }, ...working, button("Export XML...", exporting,
      { title: "Scrie în XML furnizorii, clienții, articolele, facturile sau comenzile, în forma pe care o citește importul" })));
  if (app.imports.results) {
    result.replaceChildren(el("h2", {}, "Rezultatul importului"), ...shownResults(app.imports.results, false));
    delete app.imports.results;
  }
}

export const importScreens = { importData };
