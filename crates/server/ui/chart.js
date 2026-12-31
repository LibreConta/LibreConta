// "Actualizare" of the chart of accounts after the accounting type has changed.
import { book, el, grid, open, refresh, say, text } from "./ui.js";

const list = (title, rows, columns) => (rows.length ? [el("h2", {}, `${title} (${rows.length})`), grid(columns, rows)] : []);

export async function updateChart() {
  const change = await book("POST", "/accounts/chart", {});
  await refresh();
  await open("accounts");
  const symbol = text("Simbol", "symbol");
  const name = text("Denumire", "name");
  const made = change.added.length + change.renamed.length + change.removed.length + change.retyped.length;
  say(made ? "Planul de conturi a fost actualizat" : "Planul de conturi este deja cel al tipului de contabilitate");
  document.querySelector("#screen .grid")?.before(el("div", { class: "chart-change" },
    ...list("Conturi păstrate, deși lipsesc din planul nou", change.kept, [symbol, name, text("Motiv", "reason")]),
    ...list("Conturi șterse", change.removed, [symbol, name]),
    ...list("Conturi redenumite", change.renamed, [symbol, text("Denumire veche", "old"), name]),
    ...list("Conturi cu tipul refăcut", change.retyped, [symbol, name]),
    ...list("Conturi noi", change.added, [symbol, name])));
}
