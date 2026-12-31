// VAT journals, return 300 and the statements of suppliers and customers.
import { declarationTabs } from "./declarations.js";
import { paymentGrid } from "./documents.js";
import { printSheet, sum } from "./panel.js";
import { periodOf, pick, spanOf } from "./report.js";
import { amount, app, book, button, date, el, field, grid, guarded, noteNames, open, query, say, show, text, until, values } from "./ui.js";
import { journalSheet, openDocument, vatComputation } from "./vat-journal.js";

// What the columns of the journals stand for.
const referenceNames = {
  in: { "2-3": "Din țară și importuri, 21%", "4-5": "Din țară și importuri, 11%", "6-7": "Din țară și importuri, 9%", "8-9": "Din țară și importuri, 5%",
    "10": "Scutite sau neimpozabile", "11-12": "Achiziții intracomunitare de bunuri, taxabile", "AIC servicii": "Achiziții intracomunitare de servicii",
    "externe": "Din afara UE, taxare inversă", "33-34": "TVA la plată, 21%", "35-36": "TVA la plată, 11%", "37-38": "Taxare inversă art. 331, 21%", "39-40": "Taxare inversă art. 331, 11%" },
  out: { "2-3": "Taxabile, 21%", "4-5": "Taxabile, 11%", "6-7": "Taxabile, 9%", "8-9": "Taxabile, 5%", "10": "Taxare inversă",
    "12": "Scutite sau fără TVA", "12-Y": "Servicii art. 278 (1)", "14": "Livrări intracomunitare scutite, art. 294 (2) a și d", "16": "Alte livrări scutite cu drept de deducere", "33-34": "TVA la încasare, 21%", "35-36": "TVA la încasare, 11%" },
};
// The lists that narrow the invoices of a journal, as the reference program has them. Purchases always offer
// the first; the others show only when some row asks for them.
const special = (r) => r.kind === "U" || r.kind === "H";
const lists = (rows, purchases) => [
  purchases && ["kind", "Facturi", "Toate facturile", [
    ["nondeductible", "Nedeductibil integral", (r) => r.deductibility === "I"],
    ["half", "Nedeductibil 50%", (r) => r.deductibility === "N50"]]],
  rows.some((r) => special(r) || r.document_date) && ["regime", "Regim", "Toate facturile", [
    ["special", "Facturi cu regim special (art. 311, 312)", special],
    ["normal", "Facturi cu regim normal", (r) => !special(r)],
    ["dated", "Facturi anterioare perioadei", (r) => Boolean(r.document_date)]]],
  purchases && rows.some((r) => r.kind === "P" || r.kind === "I") && ["share", "Venituri", "Toate veniturile", [
    ["whole", "Venituri taxabile integral", (r) => r.kind !== "P" && r.kind !== "I"],
    ["part", "Venituri netaxabile parțial", (r) => r.kind === "P"],
    ["none", "Venituri netaxabile integral", (r) => r.kind === "I"]]],
].filter(Boolean);

/** The journals and the returns. 398 shows only for books with sales under its regime; the
 * other returns say themselves when they do not apply. */
async function offeredTabs() {
  const { oss, payer } = await book("GET", "/vat-offers");
  // 300 and 394 are of a VAT payer and 398 of OSS sales. 301 and 390 say themselves why
  // they are empty.
  const offered = { return: payer, d394: payer, d398: oss };
  return [["in", "Jurnal de cumpărări"], ["out", "Jurnal de vânzări"],
    ...Object.entries(declarationTabs).filter(([key]) => offered[key] ?? true).map(([key, [label]]) => [key, label])];
}

async function vat(root) {
  const tabs = await offeredTabs();
  if (!tabs.some(([key]) => key === app.vatTab)) app.vatTab = "in";
  const tab = app.vatTab;
  const reload = () => open("vat");
  const tabBar = el("div", { class: "bar" }, ...tabs.map(([key, label]) => button(label, async () => {
    app.vatTab = key;
    await reload();
  }, { "aria-pressed": String(key === tab) })));
  const heading = "Jurnale de cumpărări / vânzări";
  if (declarationTabs[tab]) return declarationTabs[tab][1](root, [heading, tabBar]);
  const span = spanOf(root);
  const range = query({ from: span.from, to: span.to });
  const purchases = tab === "in";

  const data = await book("GET", `/vat-journal/${tab}${range}`);
  const rowsSlot = el("div");
  const paymentsSlot = el("div");
  const computation = el("div");
  const settled = purchases ? ["Total plătit", "Bază TVA plătită", "TVA plătită"] : ["Total încasat", "Bază TVA încasată", "TVA încasare"];
  const sums = (total, base, vatOf, paid) => [amount("Total", total), amount("Bază TVA", base), amount("TVA", vatOf),
    ...["total", "base", "vat"].map((key, at) => amount(settled[at], (r) => paid(r)?.[key] ?? "0.00"))];
  const columns = sums((r) => r.total, (r) => r.base, (r) => r.vat, (r) => r.paid);
  const waiting = data.rows.some((r) => r.unpaid)
    ? [amount("Neachitat", (r) => r.unpaid?.total ?? "0.00"), amount("Bază TVA neex", (r) => r.unpaid?.base ?? "0.00"), amount("TVA neexigibilă", (r) => r.unpaid?.vat ?? "0.00")]
    : [];
  let reference = null;
  let chosen = null;
  const state = { partner: "", kind: "", regime: "", share: "" };
  const offered = lists(data.rows, purchases);
  const shownRows = () => {
    const holds = offered.map(([name, , , options]) => options.find(([key]) => key === state[name])?.[2]).filter(Boolean);
    return data.rows.filter((r) => (!reference || r.reference === reference) && (!state.partner || r.partner === state.partner) && holds.every((hold) => hold(r)));
  };
  const showRows = () => {
    chosen = null;
    paymentsSlot.replaceChildren();
    computation.replaceChildren();
    rowsSlot.replaceChildren(grid([text("Referința", "reference"), date("Data", "date"), text("Document", "number"), text("Terț", "partner"), text("Cod fiscal", "tax_code"),
      { title: "Cota", num: true, show: (r) => r.rate.replace(/\.00$/, "") }, ...columns, ...waiting],
    shownRows(), {
      onselect: guarded(async (r) => {
        chosen = r;
        // An entry made by hand has no document.
        if (r.document === null) return paymentsSlot.replaceChildren();
        const { payments } = await book("GET", `/documents/${r.document}`);
        paymentsSlot.replaceChildren(el("h2", {}, `${purchases ? "Plățile" : "Încasările"} documentului ${r.number}`), paymentGrid(payments));
      }),
    }));
  };
  const added = (of) => Object.fromEntries(["total", "base", "vat"].map((key) => [key, sum(data.totals, (t) => of(t)?.[key] ?? "0.00")]));
  const every = { reference: "", ...added((t) => t), paid: added((t) => t.paid), ...(waiting.length ? { unpaid: added((t) => t.unpaid) } : {}) };
  const totals = grid([text("Referința", "reference"), { title: "Denumire", show: (t) => (t === every ? "Toate referințele" : referenceNames[tab][t.reference] ?? "") }, ...columns], [every, ...data.totals],
    { selected: (t) => t === every, rowClass: (t) => (t === every ? "low" : ""), onselect: (t) => { reference = t.reference; showRows(); } });
  // An entry made by hand has its explanation where a document has its partner.
  const parties = [...new Set(data.rows.filter((r) => r.document !== null).map((r) => r.partner))].sort((a, b) => a.localeCompare(b, "ro"));
  const partnerPick = pick(purchases ? "Furnizor" : "Client", "partner", purchases ? "Toți furnizorii" : "Toți clienții", parties.map((p) => [p, p]), "");
  noteNames(partnerPick, purchases ? "/suppliers" : "/customers");
  const filterBar = el("div", { class: "bar" }, partnerPick,
    ...offered.map(([name, label, all, options]) => pick(label, name, all, options.map(([key, text_]) => [key, text_]), "")),
    button("Deschid documentul", async () => {
      if (!chosen || (chosen.document === null && !chosen.entry)) return say("Selectați un document din jurnal", true);
      await openDocument(chosen);
    }),
    button(purchases ? "TVA deductibilă" : "TVA colectată", () => computation.replaceChildren(vatComputation(shownRows(), span.from, purchases))));
  filterBar.addEventListener("change", (event) => {
    state[event.target.name] = event.target.value;
    showRows();
  });
  const print_ = button("_Tipărire", () => printSheet(journalSheet(shownRows(), {
    title: purchases ? "Jurnal pentru cumpărări" : "Jurnal pentru vânzări", company: app.firm, from: span.from, to: span.to, party: purchases ? "Furnizor" : "Client",
    names: referenceNames[tab],
  })));
  showRows();
  show(root, heading, periodOf(root, reload, print_), tabBar,
    totals, filterBar, computation, rowsSlot, paymentsSlot);
}

async function statement(root, direction, title) {
  app.statementDate ||= until();
  const rows = await book("GET", `/statements/${direction}${query({ date: app.statementDate })}`);
  const slot = el("div");
  const sums = [amount("Total", (r) => r.total), amount("Neachitat", (r) => r.unpaid), amount("Scadență depășită", (r) => r.overdue)];
  const table = grid([text("Cod", "code"), text("Denumire", "name"), ...sums], rows, {
    onselect: (r) => slot.replaceChildren(el("h2", {}, `Documente neachitate: ${r.name}`),
      grid([text("Nr. doc.", "number"), date("Data", "date"), date("Scadent", "due"), ...sums], r.documents)),
  });
  const bar = el("div", { class: "bar" }, field("La data", "date", app.statementDate, { type: "date" }), button("_Tipărire", () => print()));
  bar.addEventListener("change", guarded(async () => {
    app.statementDate = values(bar).date;
    await open(app.screen);
  }));
  show(root, title, bar, table, slot);
}

export const reports = {
  vat,
  supplierStatement: (root) => statement(root, "in", "Situație furnizori"),
  customerStatement: (root) => statement(root, "out", "Situație clienți"),
};
