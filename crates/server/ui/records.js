// What belongs to one record of a table and what goes with every screen: the history on the
// Insert key, attached files, the jump to the operation, a chart, import and the numbering
// of the lines.
import { api } from "./auth.js";
import { afterShow, panel } from "./common.js";
import { download } from "./export.js";
import { fileField } from "./file-field.js";
import { importInto } from "./importing.js";
import { printSheet } from "./panel.js";
import { allowed, app, book, button, choice, el, field, guarded, localTime, open, saveFile, say, text, grid, values } from "./ui.js";

const documentScreens = { purchases: "document", sales: "document", purchasesFx: "document", salesFx: "document" };
const stockScreens = {
  transfers: "stock", consumption: "stock", production: "stock", stocktaking: "stock", objectUse: "stock",
  disassembly: "stock", specialOperations: "stock", adjustments: "stock", priceChanges: "stock",
};
const historyKinds = { ...documentScreens, ...stockScreens, entries: "entry", suppliers: "partner", customers: "partner", items: "item" };
const attachable = { ...historyKinds, employees: "employee", assets: "asset", contracts: "contract", orders: "order" };
/** The kind of the records that take files on the page in front. */
const filesOf = (root = document.querySelector("#screen")) => root?.files ?? attachable[app.screen];
const imports = { suppliers: "suppliers", customers: "customers", items: "items", purchases: "invoices", sales: "invoices", orders: "orders", entries: "entries", cash: "auto", bank: "auto" };

const selectedRow = () => {
  const tables = [...document.querySelectorAll("#screen .grid")].filter((g) => g.model);
  return (app.activeGrid?.isConnected ? app.activeGrid : tables[0])?.model.selected();
};

const changes = { add: "Adăugare", modify: "Modificare", delete: "Ștergere" };
const names = {
  type: "Tip", number: "Număr", partner: "Terț", date: "Data", due: "Scadent", notes: "Informații", account: "Cont",
  name: "Denumire", quantity: "Cantitate", price: "Preț", value: "Valoare", vat: "TVA", total: "Total", warehouse: "Gestiune",
  kind: "Fel", target: "Destinație", item: "Articol", validated: "Validat", document: "Document", debit: "Debit",
  credit: "Credit", amount: "Suma", explanation: "Explicație", code: "Cod", tax_code: "Cod fiscal", address: "Adresa",
  iban: "Cont bancar", bank: "Banca", unit: "UM", barcode: "Cod bare",
};
// The stored numbers are whole units: bani, thousandths of a piece, ten-thousandths of a leu.
const places = { amount: 100, value: 100, vat: 100, total: 100, quantity: 1000, price: 10000 };
const shown = (key, value) => {
  if (value === null || value === undefined) return "";
  return places[key] && typeof value === "number" ? String(value / places[key]) : String(value);
};

/** The changed fields as `name: old → new`, or all of them for an addition and a deletion. */
function describe({ old, new: now }) {
  const keys = Object.keys(now ?? old ?? {});
  return keys
    .filter((key) => !old || !now ? shown(key, (now ?? old)[key]) !== "" : old[key] !== now[key])
    .map((key) => {
      const title = names[key] ?? key;
      if (old && now) return `${title}: ${shown(key, old[key]) || "-"} → ${shown(key, now[key]) || "-"}`;
      return `${title}: ${shown(key, (now ?? old)[key])}`;
    })
    .join("; ");
}

async function history(what, row) {
  const rows = await book("GET", `/history/${what}/${row.id}`);
  const table = grid([
    { title: "Data și ora", show: (c) => localTime(c.at) },
    text("Utilizator", "user"), text("Operația", "action"),
    { title: "Schimbare", show: (c) => `${changes[c.change] ?? c.change}${c.part === "line" ? " linie" : c.part ? ` (${c.part})` : ""}` },
    { title: "Valori", show: (c) => el("span", { class: "pre" }, describe(c)) },
  ], rows);
  panel("Istoricul operațiilor", table, el("p", { class: "note" }, rows.length ? "Cele mai noi sunt primele." : "Nu există operații înregistrate pentru acest rând."));
}

document.addEventListener("keydown", (event) => {
  if (event.key !== "Insert" || event.ctrlKey || event.shiftKey || event.altKey || document.querySelector("dialog[open]")) return;
  if (event.target.matches?.("input, textarea, select")) return;
  const what = historyKinds[app.screen];
  if (!what) return;
  event.preventDefault();
  guarded(async () => {
    if (!app.user?.admin) return say("Istoricul este numai pentru utilizatorii de tip Admin", true);
    const row = selectedRow();
    if (!row?.id) return say("Selectați o linie", true);
    await history(what, row);
  })();
});

/** The link button is red when the selected record has files. */
async function markLinked() {
  const node = document.querySelector("#screen .tools button[data-link]");
  if (!node) return;
  const row = selectedRow();
  const list = row?.id ? await book("GET", `/attachments/${filesOf()}/${row.id}`) : [];
  node.classList.toggle("linked", list.length > 0);
}
document.addEventListener("click", (event) => {
  if (event.target.closest?.("#screen tbody tr")) setTimeout(() => markLinked().catch(() => {}), 0);
});

const attaches = (root) => filesOf(root) && !(app.user.kind === "agent" && !app.user.admin);

// As in the reference program, a file dropped on the screen is linked to the selected record.
const dropped = (event) => event.dataTransfer?.types.includes("Files") && event.target.closest?.("#screen") && !event.target.closest("dialog, .drop") && attaches();
const link = guarded(async (files) => {
  const row = selectedRow();
  if (!row?.id) return say("Selectați o linie", true);
  const base = `/api/companies/${app.firm.code}/attachments/${filesOf()}/${row.id}`;
  for (const file of files) await api("POST", `${base}?${new URLSearchParams({ name: file.name })}`, file);
  await markLinked();
  say(`Fișiere atașate: ${files.length}`);
});
document.addEventListener("dragover", (event) => { if (dropped(event)) event.preventDefault(); });
document.addEventListener("drop", (event) => {
  if (!dropped(event)) return;
  event.preventDefault();
  link([...event.dataTransfer.files]);
});

async function attachments() {
  const row = selectedRow();
  if (!row?.id) return say("Selectați o linie", true);
  const path = `/attachments/${filesOf()}/${row.id}`;
  const base = `/api/companies/${app.firm.code}${path}`;
  const holder = el("div");
  const upload = guarded(async (files) => {
    for (const file of files) await api("POST", `${base}?${new URLSearchParams({ name: file.name })}`, file);
    await draw();
    await markLinked();
  });
  const link = (a) => el("button", { type: "button", class: "file", onclick: guarded(() => saveFile(`${base}/${a.id}`, a.name)) }, a.name);
  const draw = async () => {
    const list = await book("GET", path);
    holder.replaceChildren(list.length
      ? grid([{ title: "Fișier", show: link }, { title: "Mărime (KB)", num: true, show: (a) => Math.ceil(a.size / 1024) }, text("Utilizator", "user"),
        { title: "", show: (a) => button("Elimin", async () => { await api("DELETE", `${base}/${a.id}`); await draw(); await markLinked(); }, { "aria-label": `Elimin ${a.name}` }) }], list)
      : el("p", { class: "note" }, "Nu există fișiere atașate."));
  };
  const picker = el("input", { type: "file", multiple: true, "aria-label": "Fișier de atașat" });
  picker.addEventListener("change", () => upload([...picker.files]));
  const drop = el("div", { class: "drop" }, "Trageți fișierele aici sau alegeți-le: ", fileField(picker));
  drop.addEventListener("dragover", (e) => e.preventDefault());
  drop.addEventListener("drop", (e) => { e.preventDefault(); upload([...e.dataTransfer.files]); });
  await draw();
  const dialog = panel("Fișiere atașate", drop, holder, el("div", { class: "bar" }, button("Închid", () => dialog.close())));
}

/** Opens the screen that `/entry-source` or `/document-source` names, on its record. `date`, that of
 * the record, is the day of a line of cash or bank. */
export async function openSource({ screen, id, account }, date) {
  const direction = { purchases: "in", sales: "out", purchasesFx: "in", salesFx: "out" }[screen];
  if (direction) {
    const lists = screen.endsWith("Fx") ? (app.fx ??= { in: {}, out: {} }) : app.documents;
    // A filter that is left on could hide the document.
    lists[direction] = { details: lists[direction]?.details, id };
  } else if (account) {
    app.registers[screen] = account;
    Object.assign(app, { day: date, line: id });
  } else app.entry = id;
  await open(screen);
}

async function jump() {
  const row = selectedRow();
  if (!row?.id) return say("Selectați o linie", true);
  const source = await book("GET", `/entry-source/${row.id}`);
  if (source.screen === app.screen && source.id === row.id) return say("Înregistrarea se operează în acest ecran");
  if (row.date) {
    const [year, month] = row.date.split("-").map(Number);
    app.from = `${row.date.slice(0, 7)}-01`;
    app.to = `${row.date.slice(0, 7)}-${String(new Date(year, month, 0).getDate()).padStart(2, "0")}`;
  }
  await openSource(source, row.date);
}

const number = (cell) => Number(cell.replace(/[\s\u00a0]/g, ""));

/** Bars of one numeric column of the table, by the text of another. */
function chart() {
  const tables = [...document.querySelectorAll("#screen .grid")].filter((g) => g.model);
  const table = app.activeGrid?.isConnected ? app.activeGrid : tables[0];
  if (!table) return say("Ecranul nu are un tabel", true);
  const { model } = table;
  const rows = model.rows();
  const columns = model.columns.map((c, index) => ({ c, index })).filter(({ c }) => c.title && c.title !== "✓");
  const amounts = columns.filter(({ c }) => c.num && rows.some((r) => number(model.cellText(c, r))));
  const labels = columns.filter(({ c }) => !c.num);
  if (!amounts.length || !labels.length) return say("Tabelul nu are valori de reprezentat", true);
  const heading = document.querySelector("#screen h1")?.textContent ?? "Grafic";
  const form = el("form", { class: "form" },
    field("Titlu", "title", heading),
    choice("Valoarea", "amount", amounts.map(({ c, index }) => [String(index), c.title]), String(amounts.at(-1).index)),
    choice("După", "label", labels.map(({ c, index }) => [String(index), c.title]), String(labels[0].index)));
  const holder = el("div", { class: "chart" });
  const svg = (tag, props, ...children) => {
    const node = document.createElementNS("http://www.w3.org/2000/svg", tag);
    for (const [key, value] of Object.entries(props)) node.setAttribute(key, value);
    node.append(...children);
    return node;
  };
  const draw = () => {
    const v = values(form);
    const [value, label] = [model.columns[Number(v.amount)], model.columns[Number(v.label)]];
    const sums = new Map();
    for (const r of rows) {
      const key = model.cellText(label, r);
      sums.set(key, (sums.get(key) ?? 0) + (number(model.cellText(value, r)) || 0));
    }
    const bars = [...sums].sort((a, b) => Math.abs(b[1]) - Math.abs(a[1])).slice(0, 30);
    const most = Math.max(...bars.map(([, n]) => Math.abs(n)), 1);
    holder.replaceChildren(svg("svg", { width: 640, height: bars.length * 22 + 6, role: "img", "aria-label": `${value.title} după ${label.title}` },
      ...bars.flatMap(([name, n], i) => [
        svg("text", { x: 0, y: i * 22 + 16, class: "axis" }, name.slice(0, 28)),
        svg("rect", { x: 190, y: i * 22 + 5, width: (Math.abs(n) / most) * 330, height: 14, class: n < 0 ? "loss" : "gain" }),
        svg("text", { x: 196 + (Math.abs(n) / most) * 330, y: i * 22 + 16 }, n.toLocaleString("ro-RO", { maximumFractionDigits: 2 })),
      ])));
  };
  form.addEventListener("change", draw);
  const title = () => values(form).title || heading;
  // The saved file stands alone, so it carries its title and its colours.
  const picture = () => {
    const drawn = holder.querySelector("svg").cloneNode(true);
    const height = Number(drawn.getAttribute("height"));
    drawn.setAttribute("height", height + 24);
    drawn.setAttribute("viewBox", `0 -24 640 ${height + 24}`);
    // Attributes, not a style: the policy of the page refuses inline styles.
    drawn.setAttribute("font-family", "sans-serif");
    drawn.setAttribute("font-size", "11");
    for (const bar of drawn.querySelectorAll("rect")) bar.setAttribute("fill", bar.classList.contains("loss") ? "#b3261e" : "#2b6cb0");
    drawn.prepend(svg("rect", { x: 0, y: -24, width: 640, height: height + 24, fill: "#fff" }), svg("text", { x: 0, y: -10, "font-weight": "bold" }, title()));
    return new XMLSerializer().serializeToString(drawn);
  };
  const dialog = panel(`Grafic: ${heading}`, form, holder, el("div", { class: "bar" },
    button("Salvare", () => download(new Blob([picture()], { type: "image/svg+xml" }), "grafic.svg")),
    button("Tipăresc", () => { dialog.close(); printSheet(el("h1", {}, title()), holder.cloneNode(true)); }),
    button("Închid", () => dialog.close())));
  draw();
}

async function orderXml() {
  const row = selectedRow();
  if (!row?.id) return say("Selectați o comandă", true);
  await saveFile(`/api/companies/${app.firm.code}/exports/orders?id=${row.id}`);
}

afterShow.push((root) => {
  const tools = root.querySelector(".tools");
  const extra = [];
  if (imports[app.screen] && allowed("importData")) extra.push(button("Import", () => importInto(imports[app.screen]), { title: "Import din fișiere XML, XLSX, DBF, CSV sau TXT" }));
  if (!tools) {
    if (extra.length) root.querySelector("h1")?.after(el("div", { class: "tools", role: "toolbar", "aria-label": "Butoane comune" }, ...extra));
    return;
  }
  const files = attaches(root);
  if (files) extra.push(button("Atașamente", attachments, { title: "Fișiere atașate liniei selectate", "data-link": "" }));
  if (["entries", "journal", "sheet"].includes(app.screen)) extra.push(button("Salt", jump, { title: "Ecranul operației din linia selectată" }));
  if (app.screen === "orders") extra.push(button("Generare XML", orderXml, { title: "Fișierul XML al comenzii selectate" }));
  extra.push(button("Grafic", chart, { title: "Situația grafică a tabelului" }));
  tools.append(...extra);
  if (files) markLinked().catch(() => {});
});

// A click in the top left corner of a table shows the numbers of the lines.
document.addEventListener("click", (event) => {
  const corner = event.target.closest?.(".grid thead tr:last-child th:first-child");
  // A tick that stands in that corner keeps its own click.
  if (!corner || event.target.matches("input") || event.offsetX > 14 || event.offsetY > 14) return;
  event.stopPropagation();
  corner.closest(".grid").classList.toggle("numbered");
}, true);

// While a record is being added or changed, "Adaug" waits. A panel beside the list is not such a
// record, so its "Renunț" is `sticky` and does not count.
new MutationObserver(() => {
  const busy = Boolean(document.querySelector('#screen .form button[data-key="r"]:not(.sticky)'));
  for (const node of document.querySelectorAll('#screen .records button[data-key="a"]')) {
    if (busy && !node.disabled) { node.disabled = true; node.dataset.waiting = "1"; }
    else if (!busy && node.dataset.waiting) { node.disabled = false; delete node.dataset.waiting; }
  }
}).observe(document.getElementById("place"), { childList: true, subtree: true });
