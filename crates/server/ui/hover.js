// The notes that show on hover: a partner's tax code, balance and VAT status, and the stock
// of an item in each warehouse.
import { app, book, el, money, nameOf, short } from "./ui.js";

/** A user that sees only its own records: the server refuses it the added lists. */
export const restricted = () => !app.user.admin && (app.user.kind === "agent" || Boolean(app.user.limits?.own_only));

/** `id => note` of the suppliers or customers. Empty for a user who may not read them. */
export async function partnerNotes(kind) {
  let rows = [];
  if (!restricted()) {
    try { rows = await book("GET", `/partner-notes?kind=${kind}`); } catch { /* no right to the list */ }
  }
  const yes = (value) => (value ? "Da" : "Nu");
  const notes = new Map(rows.map((r) => [r.id,
    `Cod fiscal: ${r.tax_code || "-"}\nSold la zi: ${money(r.balance)}\nPlătitor de TVA: ${yes(r.vat_payer)}${kind === "suppliers" ? `\nTVA la încasare: ${yes(r.cash_vat)}` : ""}`]));
  return (id) => notes.get(id) ?? "";
}

/** `item => note` of its stock today in each warehouse. */
export function stockNotes(levels, warehouses) {
  return (item) => {
    const held = levels.filter((s) => s.item === item);
    return held.length ? ["Stoc la zi pe gestiuni", ...held.map((s) => `${nameOf(warehouses, s.warehouse)}: ${short(s.quantity, 3)}`)].join("\n") : "";
  };
}

/** Keeps the note of the chosen option on a list of partners or items. */
export function noteOnChoice(select, note) {
  const show = () => { select.title = note(Number(select.value)); };
  select.addEventListener("change", show);
  show();
}

// While an account is typed, its name and what it holds today stand under the field.
const note = el("div", { id: "account-note", hidden: true });
document.body.append(note);
let asked = 0;
async function accountNote(input) {
  const turn = (asked += 1);
  const symbol = input.value.trim();
  note.hidden = true;
  if (!app.firm || !app.start || !app.accounts.some((a) => a.symbol === symbol)) return;
  const found = await book("GET", `/account-note?account=${encodeURIComponent(symbol)}`).catch(() => null);
  if (!found || turn !== asked || document.activeElement !== input) return;
  note.replaceChildren(el("div", {}, `Denumire ${found.name}`), el("div", {}, `Sold la zi ${money(found.balance)}${Number(found.balance) ? ` ${found.side}` : ""}`));
  const at = input.getBoundingClientRect();
  note.style.left = `${Math.min(at.left + 12, innerWidth - 260)}px`;
  note.style.top = `${at.bottom + 4}px`;
  note.hidden = false;
}
const isAccount = (node) => node?.matches?.('#screen .form input[list="account-list"]');
for (const kind of ["focusin", "change", "input"]) document.addEventListener(kind, (event) => { if (isAccount(event.target)) accountNote(event.target); else if (kind === "focusin") { asked += 1; note.hidden = true; } });
document.addEventListener("focusout", (event) => { if (isAccount(event.target)) { asked += 1; note.hidden = true; } });
