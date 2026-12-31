// The first window of a session: the companies, the date of work, "Accept" and "Renunț".
import { allowed, app, button, choose, el, field, grid, guarded, iso, open, roDate, text, today, values } from "./ui.js";
import { proposeBackup } from "./maintenance.js";

const LAST = "libreconta.firm";
/** The folder of the old program and the number there: `SAGA C.3.0 / 0001`. */
const placeOf = (file) => file.split(/[\\/]/).slice(-3, -1).join(" / ");

/** Goes on with a company: the desktop is empty, and the interval follows the day of work. */
export async function enter(firm, day = iso(today), fresh = false) {
  localStorage.setItem(LAST, firm.code);
  await choose(firm, day);
  if (!app.start) return open("opening");
  // An Agent has only the partners and the invoices.
  if (app.user.kind === "agent" && !app.user.admin) return open("sales");
  if (!fresh) await proposeBackup();
}

export function startWith(firms) {
  const usable = firms.filter((f) => !f.blocked);
  let chosen = usable.find((f) => f.code === localStorage.getItem(LAST)) ?? usable[0] ?? null;
  const table = grid([text("Cod", "code"), text("Denumirea societății", "name"), text("Cod fiscal", "tax_code"),
    ...(usable.some((f) => f.origin) ? [{ title: "Preluată din SAGA C", show: (f) => (f.origin ? `${roDate(f.taken.slice(0, 10))} ${f.taken.slice(11)}, ${placeOf(f.origin)}` : "") }] : [])], usable, { selected: (f) => f === chosen, remember: (f) => { chosen = f; } });
  table.classList.add("start-list");
  const form = el("form", { class: "start" });
  const done = (work) => async () => { dialog.close(); dialog.remove(); await work(); };
  const accept = guarded(async () => {
    if (!chosen) return;
    const { day } = values(form);
    await done(() => enter(chosen, day))();
  });
  form.append(table, el("div", {}, field("Data", "day", iso(today), { type: "date" })),
    el("div", { class: "bar" }, button("_Accept", accept, { class: "main" }),
      button("Configurare societăți", done(() => open("firms"))),
      button("_Renunț", done(() => (allowed("firms") ? open("firms") : null)))));
  form.addEventListener("submit", (e) => e.preventDefault());
  const dialog = el("dialog", { class: "choose", oncancel: (e) => e.preventDefault() }, el("h2", {}, "LibreConta"), form);
  table.addEventListener("dblclick", accept);
  form.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !e.target.matches("button")) { e.preventDefault(); accept(); }
    if (e.altKey && e.key.toLowerCase() === "a") { e.preventDefault(); accept(); }
  });
  document.body.append(dialog);
  dialog.showModal();
  table.focus();
}
