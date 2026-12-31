// What the screens share: the buttons over every table, the interval, the keys, the
// calculator and the information window.
import { download, formats } from "./export.js";
import { companyLinks } from "./general.js";
import { fieldsOf } from "./combo.js";
import { printDialog, printSetup } from "./printing.js";
import { openSheet } from "./report.js";
import { logo } from "./shell.js";
import { $, actions, app, book, button, check, choice, el, field, grid, guarded, hooks, iso, open, roDate, say, send, values } from "./ui.js";

/** A window over the screen. It closes with Escape and is removed with it. */
export function panel(title, ...content) {
  const dialog = el("dialog", { class: "panel", onclose: () => dialog.remove() }, el("h2", {}, title), ...content);
  document.body.append(dialog);
  dialog.showModal();
  return dialog;
}

const tables = () => [...document.querySelectorAll("#screen .grid:not(.aside)")].filter((g) => g.model);
/** The table last clicked, or else the first one of the screen. */
function activeTable() {
  return app.activeGrid?.isConnected && app.activeGrid.closest("#screen") ? app.activeGrid : tables()[0];
}
const named = (model) => model.columns.map((c, index) => ({ c, index })).filter(({ c }) => c.title !== "✓");
const columnChoice = (model) => choice("Coloana", "column", [["", "Toate coloanele"], ...named(model).map(({ c, index }) => [String(index), c.title])], "");

/** The reference program's "Căutare": every line that has the text, anywhere in it unless a tick says else. */
function search() {
  const { model } = activeTable();
  const form = el("form", { class: "form" }, field("Text căutat", "text"), columnChoice(model),
    check("De la început", "start", false), check("Distincție între majuscule și minuscule", "cased", false), check("Textul exact", "exact", false));
  const found = el("div", { class: "found" });
  const columns = named(model).map(({ c }) => ({ title: c.title, num: c.num, show: (row) => model.cellText(c, row) }));
  const matcher = () => {
    const v = values(form);
    if (!v.text) return null;
    const where = v.column === "" ? model.columns : [model.columns[Number(v.column)]];
    const fold = (text) => (v.cased ? text : text.toLocaleLowerCase("ro"));
    const text = fold(v.text);
    const has = (cell) => (v.exact ? cell === text : v.start ? cell.startsWith(text) : cell.includes(text));
    return (row) => where.some((column) => has(fold(model.cellText(column, row))));
  };
  const list = () => {
    const passes = matcher();
    const rows = passes ? model.rows().filter(passes) : [];
    found.replaceChildren(...(passes ? [el("p", { class: "note" }, rows.length ? `Linii găsite: ${rows.length}` : "Nu s-a găsit nimic")] : []),
      ...(rows.length ? [grid(columns, rows, { aside: true, onselect: (row) => model.select(row) })] : []));
  };
  const next = () => {
    const passes = matcher();
    if (passes && !model.next(passes)) say("Nu s-a găsit nimic", true);
  };
  const dialog = panel("Căutare", form, el("div", { class: "bar" }, button("Caut următorul", next, { class: "main" }), button("Închid", () => dialog.close())), found);
  form.addEventListener("input", list);
  form.addEventListener("submit", (e) => e.preventDefault());
  form.addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); next(); } });
}

function filter() {
  const table = activeTable();
  const { model } = table;
  const form = el("form", { class: "form" }, ...named(model).map(({ c, index }) => field(c.title, String(index))));
  const apply = () => {
    const wanted = Object.entries(values(form)).filter(([, text]) => text);
    model.filter(wanted.length ? (row) => wanted.every(([index, text]) => model.contains(row, text.toLocaleLowerCase("ro"), model.columns[index])) : null);
    dialog.close();
    if (wanted.length) say(`Filtru activ: ${model.rows().length} linii`);
  };
  const dialog = panel("Filtrare", el("p", { class: "note" }, "Liniile care conțin textele de mai jos. Datele nu se modifică."), form,
    el("div", { class: "bar" }, button("Aplic", apply, { class: "main" }), button("Anulez filtrul", () => { model.filter(null); dialog.close(); }), button("Închid", () => dialog.close())));
  form.addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); apply(); } });
}

function exportRows(title) {
  const { model } = activeTable();
  const form = el("form", { class: "form" },
    choice("Format", "format", Object.entries(formats).map(([key, [label]]) => [key, label]), "xlsx"),
    el("fieldset", {}, el("legend", {}, "Coloane exportate"), ...named(model).map(({ c, index }) => check(c.title, `c${index}`, true))));
  const dialog = panel("Export date", form, el("div", { class: "bar" }, button("Export", () => {
    const v = values(form);
    const columns = named(model).filter(({ index }) => v[`c${index}`]).map(({ c }) => c);
    if (!columns.length) return say("Alegeți cel puțin o coloană", true);
    const data = { titles: columns.map((c) => c.title), numeric: columns.map((c) => Boolean(c.num)), rows: model.rows().map((row) => columns.map((c) => model.cellText(c, row))) };
    const now = new Date();
    const two = (n) => String(n).padStart(2, "0");
    const stamp = `${two(now.getDate())}${two(now.getMonth() + 1)}-${two(now.getHours())}${two(now.getMinutes())}${two(now.getSeconds())}`;
    const name = title.toLocaleLowerCase("ro").normalize("NFD").replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "").slice(0, 40);
    download(formats[v.format][1](data), `${name}-${stamp}.${v.format}`);
    dialog.close();
  }, { class: "main" }), button("Închid", () => dialog.close())));
}

// Screens whose documents can be copied with their lines, and the route that does it.
const whole = { purchases: "documents", sales: "documents", purchasesFx: "documents", salesFx: "documents", transfers: "stock-documents", consumption: "stock-documents",
  production: "stock-documents", stocktaking: "stock-documents", objectUse: "stock-documents", disassembly: "stock-documents", specialOperations: "stock-documents" };

function copy(event) {
  const row = activeTable().model.selected();
  if (!row) return say("Selectați o linie", true);
  // Alt as in the reference program; Shift for the desktops that keep Alt+click for moving windows.
  const all = Boolean((event?.altKey || event?.shiftKey) && whole[app.screen]);
  app.clipboard = { screen: app.screen, row, all, firm: app.firm?.code };
  say(all ? "Documentul cu linii a fost copiat. „Lipire” îl dublează" : "Înregistrarea a fost copiată. „Lipire” o adaugă ca înregistrare nouă");
}

// These belong to one record only.
const own = new Set(["id", "code", "number", "internal", "account", "symbol", "barcode"]);
// These are numbers in the lists of one company: in another one they name something else.
const listed = new Set(["activity", "agent", "asset", "contract", "document", "employee", "group", "grp", "item", "order", "partner", "project", "target", "vehicle", "warehouse"]);
async function paste() {
  if (app.clipboard?.screen !== app.screen) return say("Copiați mai întâi o înregistrare din acest ecran", true);
  const elsewhere = app.clipboard.firm !== app.firm?.code;
  if (app.clipboard.all) {
    if (elsewhere) return say("Un document cu linii se dublează numai în societatea lui", true);
    await book("POST", `/${whole[app.screen]}/${app.clipboard.row.id}/duplicate`, {});
    await open(app.screen);
    return say("Documentul a fost dublat, nevalidat, cu data de azi");
  }
  const add = [...document.querySelectorAll('#screen .records button[data-key="a"]:enabled')][0];
  if (!add) return say("Acest ecran nu permite adăugarea", true);
  await add.run(new Event("click"));
  const form = document.querySelector("#screen form.form:has(button.main)");
  if (!form) return;
  for (const input of form.querySelectorAll("[name]:enabled:not([readonly])")) {
    const value = app.clipboard.row[input.name];
    if (own.has(input.name) || elsewhere && listed.has(input.name) || value === undefined || typeof value === "object" && value !== null) continue;
    if (input.type === "checkbox") input.checked = Boolean(value);
    else input.value = value ?? "";
  }
  form.dataset.dirty = "1";
}

const blank = (text) => /^-?[0\s\u00a0.]*$/.test(text);
function hideZero() {
  const { model } = activeTable();
  const numbers = model.columns.filter((c) => c.num);
  if (model.filtered()) return model.filter(null);
  if (!numbers.length) return say("Tabelul nu are solduri", true);
  model.filter((row) => !numbers.every((c) => blank(model.cellText(c, row))));
}

async function accountSheet() {
  const row = activeTable().model.selected();
  const symbol = row && [row.account, row.symbol, row.debit].find((a) => typeof a === "string" && /^\d/.test(a));
  if (!symbol) return say("Selectați o linie cu un cont", true);
  await openSheet(symbol, document.querySelector("#screen")?.win.span ?? row.date);
}

function toolbar(root, title) {
  if (!tables().length) return;
  const needs = (work) => (event) => (activeTable() ? work(event) : say("Ecranul nu are un tabel", true));
  const tool = (label, work, hint) => button(label, needs(work), { title: hint });
  root.querySelector("h1").after(el("div", { class: "tools", role: "toolbar", "aria-label": "Butoane comune" },
    tool("Căutare", search, "Caută în tabel"),
    // A list of documents has a filter of its own.
    tool("Filtrare", (event) => (root.filtering ?? filter)(event), "Arată numai liniile potrivite"),
    tool("Copiere", copy, "Copiază înregistrarea selectată. Cu Alt sau Shift: documentul cu linii"),
    tool("Lipire", paste, "Adaugă înregistrarea copiată"),
    tool("Export date", () => exportRows(title), "XLSX, CSV, TXT sau XML"),
    button("Imprimare", printDialog),
    tool("Nr. crt.", () => activeTable().classList.toggle("numbered"), "Numerotează liniile"),
    tool("Solduri zero", hideZero, "Ascunde sau arată liniile fără sume"),
    app.start ? tool("Cont", accountSheet, "Fișa contului din linia selectată") : null,
  ));
}

/** Blocked accounts are offered only in the journal entries. */
function accountList() {
  const offered = app.accounts.filter((a) => app.screen === "entries" || !a.blocked);
  $("account-list").replaceChildren(...offered.map((a) => el("option", { value: a.symbol }, a.name)));
}

function interval() {
  const slot = $("interval");
  if (!app.firm || !app.from) return slot.replaceChildren();
  slot.replaceChildren(button(`Interval (${roDate(app.from)} - ${roDate(app.to)})`, () => {
    const form = el("form", { class: "form" },
      field("De la", "from", app.from, { type: "date", required: true }),
      field("Până la", "to", app.to, { type: "date", required: true }),
      field("Luna", "month", app.from.slice(0, 7), { type: "month" }));
    const input = (name) => form.querySelector(`[name=${name}]`);
    input("month").addEventListener("change", () => {
      const [y, m] = input("month").value.split("-").map(Number);
      input("from").value = `${input("month").value}-01`;
      input("to").value = iso(new Date(y, m, 0));
    });
    const apply = async (from, to) => {
      if (!from || !to || from > to) return say("Perioada nu este validă", true);
      [app.from, app.to] = [from, to];
      dialog.close();
      interval();
      if (app.screen) await open(app.screen);
    };
    const dialog = panel("Interval de operare", form, el("div", { class: "bar" },
      button("Aplic", () => apply(input("from").value, input("to").value), { class: "main" }),
      button("Tot anul", () => apply(`${app.from.slice(0, 4)}-01-01`, `${app.from.slice(0, 4)}-12-31`)),
      button("Închid", () => dialog.close())));
  }, { title: "Interval de operare, comun tuturor ecranelor" }));
}

/** Sums, products and brackets, with a comma or a dot for the decimals. */
export function calculate(text) {
  const tokens = text.replace(/,/g, ".").match(/\d+(\.\d+)?|\.\d+|[-+*/()]|\S/g) ?? [];
  let at = 0;
  const take = () => tokens[at++];
  const factor = () => {
    const token = take();
    if (token === "-") return -factor();
    if (token === "+") return factor();
    if (token === "(") {
      const value = sum();
      if (take() !== ")") throw new Error("Lipsește o paranteză");
      return value;
    }
    const value = Number(token);
    if (token === undefined || Number.isNaN(value)) throw new Error("Expresie greșită");
    return value;
  };
  const product = () => {
    let value = factor();
    while (tokens[at] === "*" || tokens[at] === "/") value = take() === "*" ? value * factor() : value / factor();
    return value;
  };
  const sum = () => {
    let value = product();
    while (tokens[at] === "+" || tokens[at] === "-") value = take() === "+" ? value + product() : value - product();
    return value;
  };
  if (text.length > 200) throw new Error("Expresie prea lungă");
  const value = sum();
  if (at !== tokens.length || !Number.isFinite(value)) throw new Error("Expresie greșită");
  return Math.round(value * 1e6) / 1e6;
}

function calculator() {
  const target = document.activeElement?.matches?.("#screen input:not([readonly])") ? document.activeElement : null;
  const form = el("form", { class: "form" }, field("Calcul", "expression", target?.value ?? "", { inputmode: "decimal" }), field("Rezultat", "result", "", { readonly: true }));
  const input = (name) => form.querySelector(`[name=${name}]`);
  const run = guarded(() => { input("result").value = String(calculate(input("expression").value)); });
  form.addEventListener("submit", (e) => e.preventDefault());
  form.addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); run(); } });
  const dialog = panel("Calculator", form, el("div", { class: "bar" },
    button("Calculez", run, { class: "main" }),
    target ? button("Pun rezultatul în câmp", () => {
      target.value = input("result").value;
      target.dispatchEvent(new Event("input", { bubbles: true }));
      target.dispatchEvent(new Event("change", { bubbles: true }));
      dialog.close();
    }) : null,
    button("Închid", () => dialog.close())));
}

async function about() {
  const state = await (await send("/api/session")).json();
  const functions = state.functions ? state.functions.split(",").map(Number) : [];
  const sum = (list) => list.reduce((all, n) => all + n, 0);
  const dialog = panel("Despre LibreConta",
    logo(),
    el("p", {}, `LibreConta ${state.version}, previzualizare din ${state.built}${state.commit ? ` (${state.commit})` : ""}: program de contabilitate cu sursă deschisă, pentru România.`),
    el("p", { class: "bad" }, "Previzualizare: niciun contabil nu a verificat-o încă și nu a rulat cu datele unei firme reale. Lucrați o vreme și în programul vechi și comparați."),
    functions.length === 5 ? el("p", {}, `Din ${sum(functions)} de funcții cerute: ${functions[0]} făcute, ${functions[1]} făcute, dar încă neconfirmate, ${functions[2]} făcute în parte, ${functions[3]} nefăcute, ${functions[4]} fără obiect aici. Lista: docs/parity/parity.csv, în arhiva cu sursa.`) : null,
    el("p", {}, "Cotele, salariul minim și formularele sunt cele de la data de mai sus. Programul nu caută singur versiuni noi: le luați de unde aveți acest instalator."),
    el("p", {}, "Licență: GNU AGPL, versiunea 3 sau ulterioară. Fără nicio garanție."),
    el("p", { class: "note" }, "Preia societăți din SAGA C, dar nu este realizat, avizat sau susținut de SAGA Software SRL."),
    el("div", { class: "bar" }, button("Închid", () => dialog.close(), { class: "main" })));
}

/** A drop-down with many entries keeps only those that contain a typed part. */
function narrow(select) {
  const form = el("form", { class: "form" }, field("Conține", "part"));
  const apply = () => {
    const part = values(form).part.toLocaleLowerCase("ro");
    for (const option of select.options) option.hidden = option.disabled = Boolean(part) && !option.text.toLocaleLowerCase("ro").includes(part);
    const first = [...select.options].find((o) => !o.disabled && o.value);
    dialog.close();
    if (part && first && select.selectedOptions[0]?.disabled !== false) {
      select.value = first.value;
      select.dispatchEvent(new Event("change", { bubbles: true }));
    }
    select.focus();
  };
  const dialog = panel("Caută în listă", form, el("div", { class: "bar" }, button("Aplic", apply, { class: "main" })));
  form.addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); apply(); } });
}

document.addEventListener("keydown", (event) => {
  if (!event.target.matches?.("#screen .form input, #screen .form select, #screen .bar select")) return;
  if (event.target.matches("select") && event.ctrlKey && event.key === "Enter") {
    event.preventDefault();
    narrow(event.target);
    return;
  }
  // Down arrow goes to the next field, as Enter and Tab do. Lists and dates use it themselves.
  if (event.key === "ArrowDown" && event.target.matches(".form input:not([list]):not([type=date]):not([type=month]):not([type=number])")) {
    const fields = fieldsOf(event.target.closest(".form"));
    const next = fields[fields.indexOf(event.target) + 1];
    if (next) { event.preventDefault(); next.focus(); next.select?.(); }
  }
});

Object.assign(actions, { calculator, about, help: async () => { app.helpTopic = app.screen; await open("help"); } });
/** Other modules add what must follow every screen. */
export const afterShow = [toolbar, interval, accountList, printSetup, companyLinks];
hooks.shown = (root, title) => { for (const work of afterShow) work(root, title); };
hooks.fronted = accountList;
hooks.entered = interval;
