// The explanatory notes of the yearly statements: ten pages with tables and texts, kept for
// the date of the statements and printed as one document.
import { printSheet } from "./panel.js";
import { sheet, shown } from "./statement-table.js";
import { app, book, button, el, guarded, query, roDate, say } from "./ui.js";

/** The text that is on its way to the books, so that a print waits for it. */
let saving = Promise.resolve();

const read = (statement) => book("GET", `/statements/notes${query({ end: statement.end, entity: statement.entity })}`);
const short = (title) => title.replace(/^Nota /, "");

/** The pages of the notes. `state.note` is the open one. */
export async function notesPages(statement, state, reload) {
  const { notes } = await read(statement);
  const note = notes.find((n) => n.number === state.note) ?? notes[0];
  const text = el("textarea", { class: "prose", rows: note.form ? 5 : 22, "aria-label": `Textul notei ${note.number}` });
  text.value = note.text;
  const back = button("Textul standard", async () => {
    await saving;
    await book("PUT", "/statements/notes", { end: statement.end, note: note.number, text: null });
    await reload();
  }, { disabled: !note.own_text });
  text.addEventListener("change", guarded(async () => {
    saving = book("PUT", "/statements/notes", { end: statement.end, note: note.number, text: text.value });
    // A print after a refused text goes on with what the books have.
    const done = saving;
    saving = saving.catch(() => {});
    await done;
    back.disabled = false;
    say(`Textul notei ${note.number} a fost salvat`);
  }));
  const place = { end: statement.end, entity: statement.entity, form: note.form };
  const table = !note.form ? [] : note.rows.length
    ? [sheet({ rows: note.rows, titles: note.columns, place, title: note.title, reload, hundredths: note.hundredths, detail: note.number === 9 || note.number === 3 ? "Din ce se calculează" : "", first: note.number === 1 ? "Nr. inv." : "Nr." })]
    : [el("p", { class: "note" }, "Registrul imobilizărilor nu are înregistrări în acest exercițiu.")];
  return [
    el("div", { class: "bar tabs pages" }, ...notes.map((n) => button(short(n.title), async () => { state.note = n.number; await reload(); }, { "aria-pressed": String(n === note) }))),
    ...note.hints.map((hint) => el("p", { class: "bad" }, hint)),
    ...table,
    el("div", { class: "bar" }, el("strong", {}, note.form ? "Notă" : note.title), back),
    text,
  ];
}

const some = (row) => row.values.some((v) => v !== null && v !== 0);

/** All ten notes as one document, with the rows and the columns that have amounts. */
export async function printNotes(statement) {
  await saving;
  const { notes, administrator, prepared_by: author } = await read(statement);
  const firm = app.firm;
  const table = (note) => {
    const rows = note.rows.filter(some);
    const columns = note.columns.map((name, at) => ({ name, at })).filter((c) => note.rows.some((r) => r.open[c.at]));
    return el("table", {},
      el("thead", {}, el("tr", {}, el("th", {}, "Denumire"), el("th", {}, note.number === 1 ? "Nr. inv." : "Nr."), ...columns.map((c) => el("th", { class: "num" }, c.name)))),
      el("tbody", {}, ...rows.map((row) => el("tr", { class: row.total ? "sum" : "" }, el("td", {}, row.label), el("td", {}, row.number),
        ...columns.map((c) => el("td", { class: "num" }, shown(row.values[c.at], note.hundredths)))))));
  };
  printSheet(el("article", { class: "paper notes" },
    el("p", {}, firm.name, el("br"), `Cod fiscal ${firm.tax_code}, nr. registrul comerțului ${firm.trade_register}`),
    el("h1", {}, "NOTE EXPLICATIVE"), el("p", {}, `la situațiile financiare încheiate la ${roDate(statement.end)}. Sumele sunt în lei.`),
    ...notes.map((note) => el("section", {}, el("h2", {}, note.title),
      ...(note.form ? [note.rows.some(some) ? table(note) : el("p", {}, "Nu este cazul.")] : []),
      ...(note.text ? [el("p", { class: "pre" }, note.text)] : []))),
    el("div", { class: "signs" }, el("div", {}, "Administrator,", el("br"), administrator, el("div", { class: "sign" })),
      el("div", {}, "Întocmit,", el("br"), author, el("div", { class: "sign" })))));
}
