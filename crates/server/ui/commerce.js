// Cheques and promissory notes, partner statements, orders, contracts and deferrals.
import { icon } from "./icons.js";
import { panel as window_ } from "./common.js";
import { fileField } from "./file-field.js";
import { panel, printSheet, raw, small, sum, tabBar, table, tickBox } from "./panel.js";
import { mailState, sendStatements } from "./mail.js";
import { confirmationSheet, mailDrafts, ownCode, report, reportSheet } from "./sales-print.js";
import { api } from "./auth.js";
import { noteOnChoice, partnerNotes } from "./hover.js";
import { boxes, openSheet, periodOf, pick, spanOf } from "./report.js";
import { paymentGrid } from "./documents.js";
import { settlePanel } from "./treasury.js";
import { amount, app, ask, book, button, optionData, cents, check, choice, counted, date, el, field, grid, guarded, idOrNull, iso, lookup, money, nameOf, noteNames, open, period, query, roDate, saveFile, say, short, show, summed, text, today, typed, flag, values, newDate, must } from "./ui.js";

const partnerName = (p) => `${p.code} ${p.name}`;
/** The company at the head of a printed list, with its codes. */
const ownName = () => [app.firm.name, app.firm.tax_code && `c.f. ${ownCode()}`, app.firm.trade_register && `r.c. ${app.firm.trade_register}`].filter(Boolean).join(" ");
const dateShown = (value) => (value ? roDate(value) : "");

/* Cheques and promissory notes */

// The standard accounts and those of "Conturi automate".
const within = (account, list) => list.some((a) => a && (account === a || account.startsWith(`${a}.`)));
const issuedAccounts = () => ["403", "405", app.auto.notes_payable];
const instrumentAccounts = () => app.accounts.filter((a) => within(a.symbol, [...issuedAccounts(), "413", "5112", app.auto.notes_receivable]));
const issued = (account) => within(account, issuedAccounts());

async function cheques(root) {
  root.dataset.later = "Decontările apar după ce salvați documentul.";
  const account = app.instrumentAccount ?? (app.auto.notes_payable || "403");
  const paying = issued(account);
  const partnerLabel = paying ? "Furnizor" : "Client";
  const partners = await book("GET", paying ? "/suppliers" : "/customers");
  const rows = await book("GET", `/instruments${query({ account, from: app.from, to: app.to })}`);
  const settlements = await book("GET", `/instrument-settlements${query({ account })}`);
  const alerts = await book("GET", "/instrument-alerts");
  const note = await partnerNotes(paying ? "suppliers" : "customers");
  const holder = el("div");
  // Beside the list stand the invoices of the partner of a new instrument.
  const invoices = el("div", { class: "invoices", hidden: true });
  const showList = () => { invoices.hidden = true; };
  const reload = () => open("cheques");
  let chosen = null;
  let entry = null;
  const partnerAccount = (id) => partners.find((p) => p.id === id)?.account ?? "";
  // An issued note debits the partner and credits its account; a received one the reverse.
  const sides = (partner, own = account) => (paying ? [partnerAccount(partner), own] : [own, partnerAccount(partner)]);

  const add = () => {
    invoices.replaceChildren();
    showList();
    let settle = null;
    const form = panel(holder, null, [
      field("Nr. doc.", "number", "", { required: true }),
      field("Data", "date", newDate(), { type: "date", required: true }),
      field("Scadența", "due", "", { type: "date", required: true }),
      must(lookup(partnerLabel, "partner", partners, null)),
      field("Cont debit", "debit", paying ? "" : account, { readonly: true }),
      field("Cont credit", "credit", paying ? account : "", { readonly: true }),
      field("Suma", "amount", "", { inputmode: "decimal", oninput: () => settle?.total(), required: true }),
      field("Explicație", "notes"),
      check("Alertă", "alert"),
    ], async (v) => {
      const lines = settle?.lines() ?? [];
      const settled = sum(lines, (l) => l.amount);
      const total_ = v.amount ? typed(v.amount) : settled;
      // As the reference program asks: a part that no invoice takes leaves the partner's balance unexplained.
      if (Number(total_) !== Number(settled) && !(await ask("Suma rămasă nu este nulă. Situația facturilor terțului nu va fi cea reală. Continuați?", true))) return;
      await book("POST", "/instruments", {
        account, partner: Number(v.partner), number: v.number, date: v.date, due: v.due, alert: v.alert, notes: v.notes,
        amount: total_, settle: lines,
      });
      await reload();
      say("Salvat");
    });
    const input = (name) => form.querySelector(`[name=${name}]`);
    noteOnChoice(input("partner"), note);
    const showInvoices = guarded(async () => {
      const partner = Number(input("partner").value);
      if (!partner) return say(`Alegeți un ${partnerLabel.toLowerCase()}`, true);
      if (!settle) {
        const documents = await book("GET", `/open-documents${query({ direction: paying ? "in" : "out", partner })}`);
        if (Number(input("partner").value) !== partner || settle) return;
        settle = settlePanel(documents, () => Math.round(Number(typed(input("amount").value)) * 100), paying, true);
        invoices.replaceChildren(el("h2", {}, "Facturi"), settle.node);
      }
      invoices.hidden = false;
    });
    input("partner").addEventListener("change", () => {
      settle = null;
      invoices.replaceChildren();
      showList();
      [input("debit").value, input("credit").value] = sides(Number(input("partner").value));
      if (input("amount").value) showInvoices();
    });
    input("amount").addEventListener("change", () => input("partner").value && showInvoices());
    const [, cancel] = form.querySelectorAll(".bar button");
    cancel.addEventListener("click", showList);
    cancel.after(button(paying ? "Facturile _de plătit" : "Facturile _de încasat", () => (invoices.hidden ? showInvoices() : showList()),
      { title: `Arată facturile neachitate ale ${paying ? "furnizorului" : "clientului"} lângă listă; a doua apăsare le ascunde` }));
  };

  // The bank settles the ticked instruments, with a new entry or with one of the journal.
  const settle = (existing) => {
    const open_ = rows.filter((r) => Number(r.settled) < Number(r.amount));
    const inputs = open_.map((r) => small(`Decontat ${r.number}`, ""));
    const ticks = open_.map((r, i) => tickBox(`Integral ${r.number}`, false, (e) => {
      inputs[i].value = e.target.checked ? (Number(r.amount) - Number(r.settled)).toFixed(2) : "";
    }));
    panel(holder, existing ? `Detalii ${existing.document}` : "Decontare prin bancă", [
      ...(existing ? [el("p", { class: "note wide" }, `Suma neasociată: ${money(existing.unlinked)}`)]
        : [field("Data", "date", newDate(), { type: "date" }), field("Nr. document", "number"), field("Cont bancă", "bank", "5121", { list: "account-list" })]),
      el("div", { class: "wide" }, table(["Număr", "Partener", "Scadență", "Suma", "Decontat", "Integral"],
        open_.map((r, i) => [r.number, r.partner_name, roDate(r.due), money(r.amount), inputs[i], ticks[i]]))),
    ], async (v) => {
      const shares = open_.map((r, i) => ({ instrument: r.id, amount: typed(inputs[i].value) })).filter((s) => Number(s.amount));
      await book("POST", "/instrument-settlements", existing ? { entry: existing.id, shares }
        : { date: v.date, number: v.number, bank: v.bank, shares });
      await reload();
      say("Decontat");
    });
  };

  const list = grid([text("Nr. doc.", "number"), date("Data", "date"), date("Scadența", "due"),
    { title: partnerLabel, show: (r) => r.partner_name, tip: (r) => note(r.partner) },
    { title: "Cont debit", show: (r) => sides(r.partner, r.account)[0] }, { title: "Cont credit", show: (r) => sides(r.partner, r.account)[1] },
    amount("Suma", (r) => r.amount), text("Explicație", "notes"), flag("Alertă", "alert"),
    amount("Decontat", (r) => r.settled), amount("Neasociat cu facturi", (r) => r.unlinked)], rows,
  { remember: (r) => { chosen = r; }, rowClass: (r) => (Number(r.unlinked) ? "direct" : "") });
  const bank = grid([date("Data", "date"), text("Nr. doc.", "document"), text("Cont debit", "debit"), text("Cont credit", "credit"), amount("Suma", (r) => r.amount),
    amount("Neasociată", (r) => r.unlinked)], settlements, { remember: (r) => { entry = r; }, rowClass: (r) => (Number(r.unlinked) ? "direct" : "") });
  const accounts = instrumentAccounts();
  // The account says whether the papers were issued or received, so each entry says it in words.
  const accountBar = el("div", { class: "bar stay account-line" },
    choice("Cont contabil", "account", accounts.map((a) => [a.symbol, `${a.symbol} ${a.name} (${issued(a.symbol) ? "emise" : "primite"})`]), account));
  accountBar.addEventListener("change", guarded(async () => {
    app.instrumentAccount = values(accountBar).account;
    await reload();
  }));
  // The settlements are few: they stand small below, once there are some.
  bank.classList.add("below");
  show(root, "Cecuri și bilete la ordin",
    ...(alerts.length ? [el("p", { class: "bad" }, `Scadente în cel mult 5 zile: ${alerts.map((a) => `${a.number} (${roDate(a.due)})`).join(", ")}`)] : []),
    accountBar,
    period(reload),
    el("div", { class: "bar" },
      button("_Adaug", add),
      // The accounts stay: only the due date, the alert and the explanation change.
      button("_Modific", () => {
        if (!chosen) return say("Selectați un instrument", true);
        const { id, number, due, alert, notes } = chosen;
        showList();
        panel(holder, `Instrumentul ${number}`, [field("Scadența", "due", due, { type: "date", required: true }), field("Explicație", "notes", notes), check("Alertă", "alert", alert)], async (v) => {
          await book("PUT", `/instruments/${id}`, { due: v.due, notes: v.notes, alert: v.alert });
          await reload();
          say("Salvat");
        });
      }),
      button("_Șterg", async () => {
        if (!chosen) return say("Selectați un instrument", true);
        if (!await ask(`Ștergeți instrumentul ${chosen.number}?`)) return;
        await book("DELETE", `/instruments/${chosen.id}`);
        await reload();
      })),
    el("div", { class: "bar" }, button("Decontare", () => settle(null)),
      button("Detalii decontare", () => (entry ? settle(entry) : say("Selectați o decontare", true)))),
    el("div", { class: "sided" }, list, invoices), holder,
    ...(settlements.length ? [el("h2", {}, "Decontări prin bancă"), bank] : []));
}

async function chequeReport(root) {
  const span = spanOf(root);
  const filter = (app.chequeFilter ??= { received: "true", due: "", settled: "", account: "", partner: "" });
  const received = filter.received === "true";
  const partners = await book("GET", received ? "/customers" : "/suppliers");
  // With a due date the list is of what falls due by then, whenever it was issued.
  const wanted = {
    received: filter.received, settled: filter.settled, account: filter.account, partner: filter.partner,
    ...(filter.due ? { to: filter.due, by_due: true } : { from: span.from, to: span.to }),
  };
  const rows = await book("GET", `/instruments${query(Object.fromEntries(Object.entries(wanted).filter(([, v]) => v !== "")))}`);
  const title = `Situație cecuri și bilete la ordin ${received ? "primite" : "emise"}`;
  // A received instrument debits its own account and credits the partner; an issued one the reverse.
  const printed = () => {
    const line = (r) => [r.number, roDate(r.date), roDate(r.due), received ? r.account : r.partner_account, received ? r.partner_account : r.account, money(r.amount), r.notes];
    const total = (label, list_) => ["", "", "", "", label, money(sum(list_, (r) => r.amount)), ""];
    const names = [...new Set(rows.map((r) => r.partner_name))].sort((a, b) => a.localeCompare(b, "ro"));
    return table(["Nr. doc.", "Data", "Scadent", "Cont debit", "Cont credit", "Suma", "Explicație"], [...names.flatMap((name) => {
      const own = rows.filter((r) => r.partner_name === name);
      return [...own.map(line), total(`Total pe ${name}`, own)];
    }), total("Total", rows)]);
  };
  const list = grid([text("Nr. doc.", "number"), date("Data", "date"), date("Scadența", "due"), text(received ? "Client" : "Furnizor", "partner_name"), text("Cod", "partner_code"), text(received ? "Cont credit" : "Cont debit", "partner_account"),
    summed("Suma", (r) => r.amount, (all) => sum(all, (r) => r.amount)), text("Explicație", "notes"), text(received ? "Încasat cu" : "Plătit cu", "settled_with")], rows, { total: rows });
  show(root, "Situație cecuri și bilete la ordin",
    periodOf(root, (v) => { Object.assign(filter, { due: v.due, settled: v.settled, account: v.account, partner: v.partner }); return open("chequeReport"); },
      field("Scadente la", "due", filter.due, { type: "date" }),
      pick("Stare", "settled", "Decontate și nedecontate", [["true", received ? "Încasate" : "Plătite"], ["false", received ? "Neîncasate" : "Neplătite"]], filter.settled),
      pick("Cont", "account", "Toate conturile", [...instrumentAccounts().filter((a) => issued(a.symbol) !== received).map((a) => [a.symbol, a.symbol])], filter.account),
      pick(received ? "Client" : "Furnizor", "partner", received ? "Toți clienții" : "Toți furnizorii", [...partners.map((p) => [String(p.id), partnerName(p), p])], filter.partner),
      button("_Tipărire", () => printSheet(el("h1", {}, title), el("p", {}, `${app.firm.name} | ${filter.due ? `scadente la ${roDate(filter.due)}` : `${roDate(span.from)} - ${roDate(span.to)}`}`), printed()))),
    tabBar([["true", "Primite"], ["false", "Emise"]], filter.received, (key) => { Object.assign(filter, { received: key, account: "", partner: "" }); return open("chequeReport"); }),
    list);
}

/* Partner statements */

const statementTabs = [["general", "Situație generală"], ["page", "Facturi - terțul selectat"], ["late", "Scadențar"], ["notes", "Avize de expediție"], ["advances", "Avansuri"]];

/** The screen that a treasury line of an account belongs to. */
const registerOf = (account) => (account.startsWith("5314") ? "cashFx" : account.startsWith("5124") ? "bankFx" : account.startsWith("53") ? "cash" : account.startsWith("512") ? "bank" : "advances");

/** Opens the register on the day of a payment. */
async function jumpToEntry(entry) {
  const money_ = [entry.debit, entry.credit].find((a) => a.startsWith("5"));
  app.from = `${entry.date.slice(0, 7)}-01`;
  app.to = iso(new Date(Number(entry.date.slice(0, 4)), Number(entry.date.slice(5, 7)), 0));
  if (!money_) return open("entries");
  const name = money_.startsWith("542") && (await book("GET", "/currency-advances")).includes(money_) ? "advancesFx" : registerOf(money_);
  app.registers[name] = money_;
  app.day = entry.date;
  await open(name);
}

/** Opens the purchase or sale screen on one document. */
async function jumpToDocument(direction, id, currency) {
  if (currency) {
    ((app.fx ??= { in: {}, out: {} })[direction]).id = id;
    return open(direction === "in" ? "purchasesFx" : "salesFx");
  }
  app.documents[direction].id = id;
  await open(direction === "in" ? "purchases" : "sales");
}

/** The three printed reports, the confirmation of balance and the e-mail to the partners. */
function reportButtons(span, direction, currency, partner, smtp, holder, reports = true) {
  const load = (kind) => report(direction, kind, span.from, span.to, currency, partner);
  const printed = async (kind) => {
    const data = await load(kind);
    if (!data.partners.length) return say("Nu sunt date pentru raport", true);
    printSheet(reportSheet(data, kind, span.from, span.to, currency, direction));
  };
  const paper = (name, kind) => { const node = button(name, () => printed(kind)); node.prepend(icon("print")); return node; };
  return [
    ...(reports ? [button("Tipărire neachitate", () => printed("unpaid")),
      paper(direction === "in" ? "Facturi + plăți" : "Facturi + încasări", "invoices"),
      paper(direction === "in" ? "Plăți + facturi" : "Încasări + facturi", "payments")] : []),
    button("Confirmare sold", async () => {
      const data = await load("unpaid");
      if (!data.partners.length) return say("Niciun sold de confirmat", true);
      panel(holder, "Confirmare sold", [field("Titlu", "title", `Extras de cont la ${roDate(span.to)}`),
        field("Prima semnătură", "first", "Conducătorul unității"), field("A doua semnătură", "second", "Conducătorul compartimentului financiar-contabil")],
      (v) => printSheet(confirmationSheet(data, span.to, currency, v)), "_Tipărire");
    }),
    button(smtp ? "E-mail" : "E-mail (ciorne)", async () => {
      const data = await load("unpaid");
      // One message for each partner that owes something.
      const messages = data.partners.filter((p) => Number(p.open) > 0).map((p) => ({
        partner: p.partner, to: p.email, name: p.card.name, subject: `Facturi neachitate - ${data.company.name}`,
        node: reportSheet({ company: data.company, partners: [p] }, "unpaid", span.from, span.to, currency, direction),
      }));
      if (!messages.length) return say("Niciun sold de trimis", true);
      await (smtp ? sendStatements : mailDrafts)(direction, messages, currency);
    }),
  ];
}

async function statement(root, direction, title) {
  // "Reglare în FIFO" is ticked from the start, as in the reference program.
  const state = ((app.statement ??= {})[direction] ??= { tab: "general", partner: null, currency: "", hide: false, differences: false, days: 0, on: iso(today), only: false, period: false, all: false, related: false, own: false, fifo: true });
  const base = `/statement/${direction}`;
  const span = spanOf(root);
  const { smtp } = await mailState();
  const holder = el("div");
  const reload = () => open(app.screen);
  const name = direction === "in" ? "furnizori" : "clienți";
  const totals = await book("GET", `${base}/totals${query({ from: span.from, to: span.to, ...(state.currency && { currency: state.currency }) })}`);
  const currencies = await book("GET", "/book-currencies");
  const known = await book("GET", direction === "in" ? "/suppliers" : "/customers");
  const note = await partnerNotes(direction === "in" ? "suppliers" : "customers");
  const [agents, groups] = await Promise.all([book("GET", "/agents"), book("GET", `/groups/${direction === "in" ? "suppliers" : "customers"}`)]);
  const of = (id) => known.find((p) => p.id === id);
  const rows = totals.filter((r) => (!state.hide || [r.initial, r.invoiced, r.paid, r.final, r.today].some((v) => Number(v))) && (!state.differences || r.final !== r.today)
    && (!state.agent || of(r.partner)?.agent === Number(state.agent)) && (!state.group || of(r.partner)?.group === Number(state.group)));
  // The first partner is chosen from the start, as in the reference program.
  if (!rows.some((r) => r.partner === state.partner)) state.partner = rows[0]?.partner ?? null;
  const partner = totals.find((r) => r.partner === state.partner);
  const tabs = tabBar(statementTabs.map(([key, label]) => [key, key === "page" && partner ? `Facturi - ${partner.name}` : label]), state.tab, (key) => { state.tab = key; return reload(); });
  const needPartner = () => el("p", { class: "note" }, "Selectați un terț în pagina „Situație generală”.");
  const actions = (...extra) => periodOf(root, reload, ...extra);
  // The currency of the general page is also that of the partner page and of the late list.
  const inCurrency = pick("Valuta", "currency", direction === "in" ? "Toate intrările - lei" : "Toate ieșirile - lei", [["LEI", "Lei"], ...currencies.map((c) => [c, c])], state.currency,
    { onchange: (e) => { e.stopPropagation(); state.currency = e.target.value; reload(); } });
  const shownIn = state.currency ? { currency: state.currency } : {};

  const filterOf = (label, list, key) => {
    const node = pick(label, key, key === "agent" ? "Toți agenții" : "Toate grupele", list.map((x) => [String(x.id), x.name]), state[key]);
    node.addEventListener("change", (e) => { e.stopPropagation(); state[key] = e.target.value; reload(); });
    return node;
  };

  if (state.tab === "general") {
    const columns = [["initial", "Neachitat inițial"], ["invoiced", direction === "in" ? "Total intrări" : "Total ieșiri"], ["paid", direction === "in" ? "Total plăți" : "Total încasări"], ["final", "Neachitat final"], ["today", "Neachitat la zi"]];
    // The core gives the balance of the books only for an account that is the partner's own.
    const rules = {
      final: state.currency ? `neachitat inițial + ${columns[1][1].toLowerCase()} - ${columns[2][1].toLowerCase()}`
        : "soldul contului terțului la sfârșitul perioadei, și cu sumele fără factură; la un cont comun sau de casă, numai din facturi și plăți",
      today: "ce a rămas de achitat azi din facturile de până la sfârșitul perioadei",
    };
    const list = grid([text("Cod", "code"), { title: "Denumire", show: (r) => r.name, tip: (r) => note(r.partner) },
      ...columns.map(([key, label]) => ({ ...summed(label, (r) => r[key], (all) => money(sum(all, (r) => r[key]))), hint: rules[key] }))], rows,
      { total: rows, selected: (r) => r.partner === state.partner, onselect: (r) => { if (state.partner !== r.partner) { state.partner = r.partner; reload(); } } });
    const strong = (value) => el("strong", {}, value);
    const printed = (title_, list_) => printSheet(el("h1", {}, title_), el("p", {}, `${ownName()} | ${roDate(span.from)} - ${roDate(span.to)}`),
      table(["Cod", "Denumire", ...columns.map((c) => c[1])], [...list_.map((r) => [r.code, r.name, ...columns.map(([key]) => money(r[key]))]),
        ["", strong("Total"), ...columns.map(([key]) => strong(money(sum(list_, (r) => r[key]))))]]));
    show(root, title, actions(inCurrency,
        ...(agents.length ? [filterOf("Agent", agents, "agent")] : []),
        ...(groups.length ? [filterOf("Grupa", groups, "group")] : [])), tabs,
      el("span", { class: "narrow" }, check("Ascunde soldurile nule", "hide", state.hide, { onchange: (e) => { state.hide = e.target.checked; reload(); } }),
        check("Doar diferențe final / la zi", "differences", state.differences, { onchange: (e) => { state.differences = e.target.checked; reload(); } })),
      el("div", { class: "bar" },
        button("_Tipărire", () => printed(`Situația ${name}`, rows)),
        button("Fișa contului", async () => {
          if (!partner) return say("Selectați un terț", true);
          await openSheet(of(state.partner).account, span);
        }),
        button("Reglare automată pentru toți", async () => {
          const made = await book("POST", `${base}/matching`, { partner: null, fifo: state.fifo });
          await reload();
          say(`Legături făcute: ${made}`);
        })),
      el("div", { class: "bar" }, ...reportButtons(span, direction, state.currency, null, smtp, holder)),
      holder, list, el("p", { class: "note" }, `Neachitat final: ${rules.final}. Neachitat la zi: ${rules.today}.`));
    return;
  }

  if (state.tab === "page") {
    if (!partner) return show(root, title, tabs, needPartner());
    const data = await book("GET", `${base}/page${query({ from: span.from, to: span.to, partner: state.partner, ...shownIn })}`);
    let invoice = null;
    let money_ = null;
    const lower = el("div");
    const paidWord = direction === "in" ? "plată" : "încasare";
    // The partner account of a payment and the money account on its other side.
    const sides = (p) => (direction === "in" ? [p.debit, p.credit] : [p.credit, p.debit]);
    const showPayments = () => {
      const linked = new Set(invoice ? invoice.payments.map((p) => p.id) : []);
      let listed = state.open ? data.payments.filter((p) => Number(p.unlinked)) : data.payments;
      if (state.own) listed = listed.filter((p) => invoice && p.documents.includes(invoice.id));
      lower.replaceChildren(el("h2", {}, direction === "in" ? "Plăți" : "Încasări"),
        grid([date("Data", "date"), text("Nr. document", "document"), text("Explicație", "explanation"),
          { title: direction === "in" ? "Cont furnizor" : "Cont client", show: (p) => sides(p)[0] },
          { title: `Cont ${paidWord}`, show: (p) => sides(p)[1] },
          summed(direction === "in" ? "Suma plătită" : "Suma încasată", (p) => p.amount, (all) => sum(all, (p) => p.amount)), amount("Neasociată", (p) => p.unlinked)],
        listed, { total: listed, remember: (p) => { money_ = p; }, selected: (p) => invoice && p.documents.includes(invoice.id), rowClass: (p) => (Number(p.unlinked) ? "direct" : "") }),
        paymentTools,
        ...(invoice && linked.size ? [el("h2", {}, `Legăturile facturii ${invoice.number}`), paymentGrid(invoice.payments)] : []));
    };
    // As the "Reglare" window of the reference program: every payment and invoice that is still open, of any
    // date; a chosen payment is spread over chosen invoices, or the program pairs them.
    const link = async () => {
      const whole = await book("GET", `${base}/page${query({ from: "1990-01-01", to: span.to, partner: state.partner })}`);
      const payments = whole.payments.filter((p) => Number(p.unlinked));
      const open_ = whole.invoices.filter((i) => Number(i.unpaid) > 0);
      let chosen = payments.find((p) => p.id === money_?.id) ?? payments[0] ?? null;
      const inputs = open_.map((i) => small(`Achitat ${i.number}`, "", { inputmode: "decimal" }));
      const spent = el("output");
      const rest = el("output");
      const settled = () => inputs.reduce((all, input) => all + cents(typed(input.value || "0")), 0);
      const left = () => cents(chosen?.unlinked ?? "0") - settled();
      const count = () => { spent.textContent = money((settled() / 100).toFixed(2)); rest.textContent = money((left() / 100).toFixed(2)); };
      const ticks = open_.map((i, at) => tickBox(`Integral ${i.number}`, false, (e) => {
        inputs[at].value = "";
        const value = Math.min(cents(i.unpaid), left());
        if (e.target.checked && value > 0) inputs[at].value = (value / 100).toFixed(2);
        count();
      }));
      for (const input of inputs) input.addEventListener("input", count);
      const automatic = async (partner_) => {
        const made = await book("POST", `${base}/matching`, { partner: partner_, fifo: state.fifo });
        dialog.close();
        await reload();
        say(`Legături făcute: ${made}`);
      };
      const accept = async () => {
        if (!chosen) return say("Selectați o plată neasociată", true);
        const given = open_.map((i, at) => [i, inputs[at].value.trim()]).filter(([, value]) => value);
        if (!given.length) return say("Completați suma achitată", true);
        if (left() && !await ask("Suma rămasă este diferită de 0. Continuați?")) return;
        for (const [i, value] of given) await book("POST", "/payment-links", { entry: chosen.id, document: i.id, amount: typed(value) });
        dialog.close();
        await reload();
        say("Plata a fost asociată");
      };
      const dialog = window_(`Reglare: ${partner.name}`,
        grid([date("Data", "date"), text("Nr. doc.", "document"), text("Explicație", "explanation"), { title: "Cont", show: (p) => sides(p)[0] }, { title: `Cont ${paidWord}`, show: (p) => sides(p)[1] },
          summed("Suma neasociată", (p) => p.unlinked)], payments, { aside: true, selected: (p) => p === chosen, onselect: (p) => { chosen = p; for (const input of inputs) input.value = ""; for (const tick of ticks) tick.checked = false; count(); } }),
        table(["Data", "Nr. factură", "Cont", "Total", "Neachitat", "Achitat", "Integral"], open_.map((i, at) => [roDate(i.date), i.number, i.account, money(i.owed), money(i.unpaid), inputs[at], ticks[at]])),
        el("div", { class: "bar" }, el("span", {}, "Suma stinsă ", spent), el("span", {}, "Suma rămasă ", rest)),
        el("div", { class: "bar" },
          check("Reglare în FIFO", "fifo", state.fifo, { onchange: (e) => { state.fifo = e.target.checked; } }),
          button("Reglare automată", () => automatic(state.partner)),
          button(direction === "in" ? "Reglare automată pentru toți furnizorii" : "Reglare automată pentru toți clienții", () => automatic(null))),
        el("div", { class: "bar" }, button("_Accept", accept, { class: "main" }), button("_Renunț", () => dialog.close())));
      count();
    };
    // One payment, or all of one number, with the invoices that it settles.
    const printPayment = async (same) => {
      if (!money_) return say(direction === "in" ? "Selectați o plată" : "Selectați o încasare", true);
      const data_ = await report(direction, "payments", span.from, span.to, state.currency, state.partner);
      const wanted = data_.partners.flatMap((p) => p.rows.filter((r) => r.number === money_.document && (same || (r.date === money_.date && r.account === sides(money_)[1]))).map((r) => [p, r]));
      if (!wanted.length) return say("Nu sunt date pentru raport", true);
      const rows = wanted.map(([, r]) => r);
      printSheet(reportSheet({ company: data_.company, partners: [{ ...wanted[0][0], rows, total: sum(rows, (r) => r.total) }] }, "payments", span.from, span.to, state.currency, direction));
    };
    const shownInvoices = state.open ? data.invoices.filter((i) => Number(i.unpaid)) : data.invoices;
    // The list holds the invoices of the period, so none of them was open before it.
    const figures = [["Neachitat inițial", () => "0.00"], ["Total", (d) => d.owed], [direction === "in" ? "Plăți" : "Încasări", (d) => d.paid],
      ["Neachitat final", (d) => d.final], ["Neachitat la zi", (d) => d.unpaid]];
    const invoices = grid([date("Data", "date"), text("Nr. document", "number"), text("Cont", "account"),
      ...figures.map(([label, read]) => summed(label, read, (all) => sum(all, read))), date("Scadent", "due")], shownInvoices,
    { total: shownInvoices, onselect: (d) => { invoice = d; showPayments(); } });
    const correct = () => {
      if (!invoice) return say("Selectați o factură", true);
      // The corrected amount is that in lei.
      if (state.currency && state.currency !== "LEI") return say("Corectarea neachitatului se face în vederea în lei", true);
      panel(holder, `Neachitat la zi - factura ${invoice.number}`, [
        el("p", { class: "note wide" }, "Se folosește doar când legăturile sunt greșite, iar contabilitatea este corectă. Nu se face niciun articol contabil."),
        field("Neachitat la zi", "unpaid", invoice.unpaid, { inputmode: "decimal" })], async (v) => {
        await book("PUT", `/documents/${invoice.id}/unpaid`, { unpaid: typed(v.unpaid) });
        await reload();
        say("Neachitatul a fost corectat");
      });
    };
    // As in the reference program, the tools of each table stand under it.
    const invoiceTools = el("div", { class: "bar" },
      button("Anulare legături", async () => {
        if (!invoice?.payments.length && money_?.documents.length) {
          if (!await ask(`Desfaceți facturile de la ${direction === "in" ? "plata" : "încasarea"} ${money_.document}? Înregistrările contabile rămân.`)) return;
          await book("DELETE", `/payment-links/entry/${money_.id}`);
          return reload();
        }
        if (!invoice?.payments.length) return say("Selectați o factură cu plăți sau o plată asociată", true);
        if (!await ask(`Ștergeți legăturile facturii ${invoice.number}? Înregistrările contabile rămân.`)) return;
        for (const p of invoice.payments) await book("DELETE", `/payment-links/${p.id}`);
        await reload();
      }),
      button("Corectare neachitat", correct),
      button("Salt la factură", () => (invoice ? jumpToDocument(direction, invoice.id, false) : say("Selectați o factură", true))));
    const paymentTools = el("div", { class: "bar" },
      button("Anulare legături plată", async () => {
        if (!money_?.documents.length) return say("Selectați o plată cu facturi", true);
        if (!await ask(`Ștergeți legăturile plății ${money_.document}? Înregistrarea contabilă rămâne.`)) return;
        await book("DELETE", `/payment-links/entry/${money_.id}`);
        await reload();
      }),
      button("Salt la plată", () => (money_ ? jumpToEntry(money_) : say("Selectați o plată", true))),
      button(direction === "in" ? "Tipărire plată" : "Tipărire încasare", () => printPayment(false)),
      button("Tipărire pe document", () => printPayment(true)));
    showPayments();
    const general = () => {
      const head = ["Data", "Nr. document", "ID SPV", "Neachitat inițial", "Total", direction === "in" ? "Plăți" : "Încasări", "Neachitat final"];
      const rows = data.invoices.map((i) => [roDate(i.date), i.number, i.spv_id, "0.00", money(i.owed), money(i.paid), money(i.final)]);
      const totals = ["0.00", ...["owed", "paid", "final"].map((key) => money(sum(data.invoices, (i) => i[key])))];
      printSheet(el("h1", {}, `Situație facturi ${direction === "in" ? "de la furnizorul" : "la clientul"} ${partner.name}`),
        el("p", {}, `${ownName()} | ${roDate(span.from)} - ${roDate(span.to)} | Cont ${of(state.partner).account}`),
        table(head, [...rows, [el("strong", {}, "Total general"), "", "", ...totals.map((t) => el("strong", {}, t))]]));
    };
    show(root, title, actions(inCurrency, check("Ascunde liniile stinse", "open", state.open ?? false, { onchange: (e) => { state.open = e.target.checked; reload(); } }),
      check(`Afișează numai ${direction === "in" ? "plățile" : "încasările"} facturii curente`, "own", state.own, { onchange: (e) => { state.own = e.target.checked; reload(); } })), tabs,
      el("div", { class: "bar" },
        button("Reglare", link),
        button("Verificare", async () => {
          const broken = await book("GET", `${base}/broken-links`);
          if (!broken.length) return say("Nu există neconcordanțe între facturi și plăți");
          // Each link is asked about on its own.
          for (const link_ of broken) {
            if (await ask(`Diferențe între ${paidWord === "plată" ? "plata" : "încasarea"} ${link_.number} din ${roDate(link_.date)} (${money(link_.amount)}) și factura ${link_.invoice}. Ștergeți legătura?`)) await book("DELETE", `/payment-links/${link_.id}`);
          }
          await reload();
        }),
        button("_Tipărire", general)),
      el("div", { class: "bar" }, ...reportButtons(span, direction, state.currency, state.partner, smtp, holder)),
      holder, el("div", {}, el("h2", {}, "Facturi"), invoices, invoiceTools), lower);
    return;
  }

  if (state.tab === "late") {
    let late = await book("GET", `${base}/overdue${query({ date: state.on, days: state.days, ...(state.only && state.partner && { partner: state.partner }), ...(state.period && { from: span.from }), ...shownIn })}`);
    if (state.period) late = late.filter((l) => l.date <= span.to);
    const columns = [{ title: "Denumire", show: (l) => l.partner }, text("Nr. document", "number"), text("Cont", "account"), date("Data doc.", "date"), date("Scadent", "due"),
      { title: "Zile scadență", num: true, show: (l) => l.days }, summed("Total", (l) => l.total, (all) => sum(all, (l) => l.total)),
      summed("Neachitat", (l) => l.unpaid, (all) => sum(all, (l) => l.unpaid))];
    // The printed list has each partner on its own, with its sums, and the sums of all.
    const partnersOf = () => [...new Set(late.map((l) => l.code))].map((code) => late.filter((l) => l.code === code));
    const heading = (list) => el("strong", {}, `${list[0].partner} (${list[0].code})  Cont ${list[0].account ?? ""}  CUI ${list[0].tax_code}`);
    const strong = (value) => el("strong", {}, value);
    const printed = (name_, intervals) => {
      const head = ["Nr. document", "Data", "Scadent", "Zile scadență", "ID SPV", "Total", ...(intervals.length ? intervals.map((i) => `${i} zile`) : ["Neachitat"])];
      const sums = (list) => [strong(money(sum(list, (l) => l.total))), ...(intervals.length ? intervals.map((i) => strong(money(sum(list.filter((l) => l.interval === i), (l) => l.unpaid)))) : [strong(money(sum(list, (l) => l.unpaid)))])];
      const line = (l) => [l.number, roDate(l.date), roDate(l.due), l.days, l.spv, money(l.total), ...(intervals.length ? intervals.map((i) => (l.interval === i ? money(l.unpaid) : "")) : [money(l.unpaid)])];
      const rows = partnersOf().flatMap((list) => [[heading(list), ...head.slice(1).map(() => "")], ...list.map(line), [strong("Total partener"), "", "", "", "", ...sums(list)]]);
      printSheet(el("h1", {}, name_), el("p", {}, `${ownName()} | Facturi scadente neachitate la data ${roDate(state.on)}`),
        table(head, [...rows, [strong("Total general"), "", "", "", "", ...sums(late)]]));
    };
    const change = (key) => ({ onchange: (e) => { state[key] = e.target.type === "checkbox" ? e.target.checked : e.target.type === "number" ? Number(e.target.value) : e.target.value || iso(today); reload(); } });
    show(root, title, actions(inCurrency, field("Scadente de (zile)", "days", String(state.days), { type: "number", min: "0", ...change("days") }),
      field("Zile la data", "on", state.on, { type: "date", ...change("on") }),
      check("Doar terțul selectat", "only", state.only, change("only")), check("Doar facturile perioadei", "period", state.period, change("period"))), tabs,
    el("div", { class: "bar" },
      button("_Tipărire", () => printed(`Scadențar ${name}`, [])),
      button("Pe intervale", () => printed(`Scadențar ${name} pe intervale`, ["0-30", "31-60", "61-90", "91-120", "121-180", "peste 180"]))),
    grid(columns, late, { total: late }));
    return;
  }

  if (state.tab === "notes") {
    if (!partner && !state.all) return show(root, title, actions(check("Toate", "all", state.all, { onchange: (e) => { state.all = e.target.checked; reload(); } })), tabs, needPartner());
    let notes = await book("GET", `${base}/notes${query({ from: span.from, to: span.to, ...(!state.all && { partner: state.partner }) })}`);
    if (state.hide) notes = notes.filter((n) => Number(n.to_invoice));
    const lines = el("div");
    const invoicesOf = el("div", { class: "beside" });
    let note = null;
    // The invoices of the period: of the chosen note, or of all the notes listed.
    const related = () => {
      const chosen = state.related ? (note ? [note] : []) : notes;
      const found = new Map(chosen.flatMap((n) => n.invoices).filter((i) => i.date >= span.from && i.date <= span.to).map((i) => [`${i.number} / ${roDate(i.date)}`, i]));
      invoicesOf.replaceChildren(check("Facturi corespondente", "related", state.related, { onchange: (e) => { e.stopPropagation(); state.related = e.target.checked; related(); } }),
        grid([{ title: "Nr. / Data document", show: (label) => label }], [...found.keys()], { aside: true }));
    };
    const sums = (label, key) => summed(label, (n) => n[key], (all) => sum(all, (n) => n[key]));
    const billed = [sums("Valoare", "value"), sums("TVA", "vat"), sums("Total", "total"), sums("Total facturat", "invoiced"), sums("Total de facturat", "to_invoice")];
    const list = grid([{ title: direction === "in" ? "Furnizor" : "Client", show: (n) => n.partner }, date("Data", "date"), text("Nr. document", "number"), ...billed], notes, {
      total: notes,
      onselect: (n) => {
        note = n;
        const quantity = (label, key) => ({ title: label, num: true, show: (l) => short(l[key]) });
        lines.replaceChildren(el("h2", {}, `Detalii aviz ${n.number}`), grid([text("Cod", "code"), text("Denumire", "name"), quantity("Cantitate", "quantity"),
          quantity("Cantitate facturată", "invoiced"), quantity("Cantitate de facturat", "to_invoice"), { title: "Preț", num: true, show: (l) => money(short(l.price, 2)) },
          amount("Valoare", (l) => l.value), amount("Total", (l) => l.total), amount("Total facturat", (l) => l.invoiced_total), amount("Total de facturat", (l) => l.to_invoice_total)], n.lines));
        if (state.related) related();
      },
    });
    related();
    show(root, title, actions(check("Toate", "all", state.all, { onchange: (e) => { state.all = e.target.checked; reload(); } }),
      check("Ascunde avizele facturate integral", "hide", state.hide, { onchange: (e) => { state.hide = e.target.checked; reload(); } }),
      button("_Tipărire", () => printSheet(el("h1", {}, "Situația avizelor"), el("p", {}, `${ownName()} | ${roDate(span.from)} - ${roDate(span.to)}`),
        ...notes.flatMap((n) => [el("h2", {}, `${n.partner} | aviz ${n.number} din ${roDate(n.date)}`),
          table(["Articol", "Cantitate", "Cantitate facturată", "Cantitate de facturat", "Valoare", "TVA", "Total", "Total facturat", "Total de facturat"], [
            ...n.lines.map((l) => [l.name, short(l.quantity), short(l.invoiced), short(l.to_invoice), money(l.value), money(l.vat), money(l.total), money(l.invoiced_total), money(l.to_invoice_total)]),
            ["Total aviz", "", "", "", ...["value", "vat", "total", "invoiced", "to_invoice"].map((key) => money(n[key]))]])]),
        el("p", { class: "due" }, `Total general: ${money(sum(notes, (n) => n.total))}, facturat ${money(sum(notes, (n) => n.invoiced))}, de facturat ${money(sum(notes, (n) => n.to_invoice))}`)))), tabs,
    el("div", { class: "bar" },
      button("Salt la aviz", () => (note ? jumpToDocument(direction, note.id, false) : say("Selectați un aviz", true))),
      ...(partner ? reportButtons(span, direction, "", state.partner, smtp, holder, false) : [])),
    holder, el("div", { class: "sided" }, list, invoicesOf), lines);
    return;
  }

  let totalsOf = (await book("GET", `${base}/advance-totals${query(span)}`)).map((t) => ({ ...t, balance: sum([t.initial, t.given, -Number(t.settled)], (v) => v) }));
  if (state.hide) totalsOf = totalsOf.filter((t) => Number(t.balance));
  // The first partner with advances is chosen when the selected one has none.
  const chosen = totalsOf.find((t) => t.partner === state.partner) ?? totalsOf[0];
  const sums = (label, key) => summed(label, (t) => t[key], (all) => sum(all, (t) => t[key]));
  const upper = grid([text("Cod", "code"), text("Denumire", "name"), sums("Sold inițial", "initial"), sums("Facturat", "given"), sums("Stornat", "settled"), sums("Sold", "balance")], totalsOf,
    { total: totalsOf, selected: (t) => t === chosen, onselect: (t) => { if (chosen !== t) { state.partner = t.partner; reload(); } } });
  const advances = chosen ? await book("GET", `${base}/advances${query({ from: span.from, to: span.to, partner: chosen.partner })}`) : [];
  let running = chosen?.initial ?? "0.00";
  for (const a of advances) a.balance = running = sum([running, a.given, -Number(a.settled)], (v) => v);
  // The record behind an advance is a treasury line or a document.
  const jump = async (advance) => {
    const found = (await book("GET", `/entries${query({ from: advance.date, to: advance.date })}`)).find((e) => e.id === advance.entry);
    if (found && [found.debit, found.credit].some((a) => a.startsWith("5"))) return jumpToEntry(found);
    const documents = await book("GET", `/documents${query({ direction, partner: chosen.partner, from: advance.date, to: advance.date })}`);
    const document_ = documents.find((d) => d.number === advance.number);
    if (document_) return jumpToDocument(direction, document_.id, false);
    await open("entries");
  };
  let advance = null;
  const lower = grid([date("Data", "date"), text("Nr. doc.", "number"), text("Explicație", "explanation"), text("Cont avansuri", "account"),
    amount("Facturat", (a) => a.given), amount("Stornat", (a) => a.settled), summed("Sold", (a) => a.balance)], advances, { remember: (a) => { advance = a; } });
  const head = ["Data", "Nr. doc.", "Explicație", "Cont avansuri", "Facturat", "Stornat", "Sold"];
  show(root, title, actions(check("Ascunde soldurile nule", "hide", state.hide, { onchange: (e) => { state.hide = e.target.checked; reload(); } }),
    button("_Tipărire", () => printSheet(el("h1", {}, `Avansuri: ${chosen?.name ?? ""}`), el("p", {}, `${ownName()} | ${roDate(span.from)} - ${roDate(span.to)}`),
      table(head, advances.map((a) => [roDate(a.date), a.number, a.explanation, a.account, money(a.given), money(a.settled), money(a.balance)]))))), tabs,
  el("div", { class: "bar" }, button("Salt", () => (advance ? jump(advance) : say("Selectați o înregistrare", true)))),
  upper, el("h2", {}, "Înregistrări"), lower);
}

/* Orders */

/** What a field means, on the field and on its title. */
const hinted = (node, title) => Object.assign(node, { title });
const deliveryHint = "Termenul promis";
const closedHint = "Se completează când comanda este livrată sau anulată; goală: comandă activă";

async function orders(root) {
  // All orders show from the start, as in the reference program: an invoiced one stays, with its closing date.
  const state = (app.orders ??= { direction: "out", open: "", id: null });
  const [items, partners, warehouses, itemTypes] = await Promise.all(["/items", state.direction === "out" ? "/customers" : "/suppliers", "/warehouses", "/item-types"].map((p) => book("GET", p)));
  const kindName = state.direction === "out" ? "Ieșire" : "Intrare";
  const rows = await book("GET", `/orders${query({ direction: state.direction, from: app.from, to: app.to, ...(state.open && { open: state.open }) })}`);
  const view = rows.some((r) => r.id === state.id) ? await book("GET", `/orders/${state.id}`) : null;
  const activities = view?.lines.some((l) => l.activity) ? await book("GET", "/groups/activities") : [];
  const holder = el("div");
  const reload = () => open("orders");
  let line = null;
  let consumption = null;
  const need = (work) => () => (view ? work() : say("Selectați o comandă", true));

  const header = (order) => {
    const h = order ?? { number: "", date: newDate(), delivery: "", closed: "", partner: null, currency: "", notes: "" };
    panel(holder, null, [
      // The kind is that of the list; it is chosen among the filters, and the row says which.
      field("Tip comandă", "kind_shown", kindName, { readonly: true }),
      field("Nr. comandă", "number", h.number, order ? {} : { placeholder: "automat" }),
      field("Data", "date", h.date, { type: "date", required: true }),
      must(lookup("Partener", "partner", partners, h.partner)),
      field("Valuta", "currency", h.currency, { placeholder: "lei" }),
      hinted(field("Data livrării", "delivery", h.delivery ?? "", { type: "date" }), deliveryHint),
      hinted(field("Data închiderii", "closed", h.closed ?? "", { type: "date" }), closedHint),
      field("Informații", "notes", h.notes),
    ], async (v) => {
      const body = { direction: state.direction, number: v.number, date: v.date, delivery: v.delivery || null, closed: v.closed || null, partner: Number(v.partner), currency: v.currency, notes: v.notes };
      state.id = await book(order ? "PUT" : "POST", order ? `/orders/${order.id}` : "/orders", body) ?? order.id;
      await reload();
      say("Comanda a fost salvată");
    });
  };
  const editLine = (existing) => {
    const l = existing ?? { item: null, name: "", unit: "BUC", rate: "21.00", quantity: "1.000", price: "0.0000", delivery: "", closed: "" };
    const form = panel(holder, null, [
      choice("Articol", "item", [["", "Nedefinit"], ...items.map((i) => [String(i.id), `${i.code} ${i.name}`, i])], String(l.item ?? "")),
      field("Denumire", "name", l.name, { maxlength: 100, required: true }), field("UM", "unit", l.unit), field("TVA %", "rate", short(l.rate)),
      field("Cantitate", "quantity", short(l.quantity), { inputmode: "decimal", required: true }), field("Preț unitar", "price", short(l.price, 2), { inputmode: "decimal" }),
      field("Data livrării", "delivery", l.delivery ?? "", { type: "date" }), field("Data închiderii", "closed", l.closed ?? "", { type: "date" }),
    ], async (v) => {
      await book(existing ? "PUT" : "POST", `/orders/${state.id}/lines${existing ? `/${existing.id}` : ""}`, {
        item: idOrNull(v.item), name: v.name, unit: v.unit, rate: v.rate || null, quantity: raw(v.quantity), price: raw(v.price), delivery: v.delivery || null, closed: v.closed || null,
      });
      await reload();
    });
    form.querySelector("[name=item]").addEventListener("change", (e) => {
      const item = items.find((i) => i.id === Number(e.target.value));
      if (!item) return;
      form.querySelector("[name=name]").value = item.name;
      form.querySelector("[name=unit]").value = item.unit;
      form.querySelector("[name=price]").value = item.price ?? "0";
    });
  };
  const editConsumption = (c) => panel(holder, "Consum", [must(lookup("Articol", "item", items, c?.item ?? null)), field("Cantitate", "quantity", c ? short(c.quantity) : "1", { inputmode: "decimal", required: true })], async (v) => {
    await book(c ? "PUT" : "POST", `/orders/${state.id}/consumptions${c ? `/${c.id}` : ""}`, { item: Number(v.item), quantity: raw(v.quantity) });
    await reload();
  });
  const invoice = () => panel(holder, "Factură din comandă", [
    field("Data facturii", "date", newDate(), { type: "date" }), lookup("Gestiune", "warehouse", warehouses.filter((w) => w.kind === "quantity"), warehouses[0]?.id),
  ], async (v) => {
    const made = await book("POST", `/orders/${state.id}/invoice`, { date: v.date, warehouse: idOrNull(v.warehouse) });
    await reload();
    say(`S-a creat factura ${made.number}, nevalidată`);
  });

  const lineRows = () => view.lines.map((l) => [l.name, l.unit, short(l.quantity), money(short(l.price, 2)), money(l.value), money(l.vat), dateShown(l.delivery), short(l.invoiced, 0)]);
  const lineHead = ["Denumire", "UM", "Cantitate", "Preț unitar", "Valoare", "TVA", "Data livrării", "Facturat"];
  const consumptionTable = () => table(["Articol", "UM", "Cantitate"], view.consumptions.map((c) => [c.name, c.unit, short(c.quantity)]));
  // A side of the order, with the codes that name it.
  const side = (label, name, code, register) => el("p", {}, `${label}: ${name}`, code ? `, CIF ${code}` : "", register ? `, RC ${register}` : "");
  const printed = (title, withLines, withConsumptions) => {
    const other = partners.find((p) => p.id === view.partner);
    const own = [app.firm.name, app.firm.tax_code && ownCode(), app.firm.trade_register];
    const [supplier, customer] = state.direction === "out" ? [own, [view.partner_name, other?.tax_code, other?.trade_register]] : [[view.partner_name, other?.tax_code, other?.trade_register], own];
    printSheet(
      el("h1", {}, `${title} ${view.number} din ${roDate(view.date)}`),
      view.closed || view.delivery ? el("p", {}, [view.delivery && `Data livrării: ${roDate(view.delivery)}`, view.closed && `Data închiderii: ${roDate(view.closed)}`].filter(Boolean).join(" | ")) : null,
      side("Furnizor", ...supplier), side("Client", ...customer),
      withLines ? table(["Cod", "Denumire", "UM", "Cantitate", "Preț unitar", "Valoare", "TVA", "Total", "Livrare"], [
        ...view.lines.map((l) => [l.code, l.name, l.unit, short(l.quantity), money(short(l.price, 2)), money(l.value), money(l.vat), money(l.total), dateShown(l.delivery ?? view.delivery)]),
        ["", "Total", "", "", "", money(view.value), money(view.vat), money(view.total), ""]]) : null,
      withLines ? el("p", {}, `Total: ${money(view.total)} ${view.currency || "lei"}`) : null,
      withConsumptions ? consumptionTable() : null,
      el("p", {}, "Semnătura: ......................"));
  };
  // The title of the printed order can be typed over, as in the reference program.
  const titled = () => panel(holder, "Tipărire comandă", [field("Titlu", "title", "Comanda")], (v) => printed(v.title, true, false), "_Tipărire");
  const statusHead = ["Nr.", "Partener", "Data livrării", "Închidere", "Zile întârziere", "Valoare", "Nefacturat"];
  const statusCells = () => rows.map((r) => [r.number, r.partner_name, dateShown(r.delivery), dateShown(r.closed), r.days_late, money(r.total), money(r.uninvoiced)]);
  const byItem = async () => {
    const totals = new Map();
    for (const r of rows) {
      for (const l of (await book("GET", `/orders/${r.id}`)).lines) {
        const sum_ = totals.get(l.name) ?? [0, 0];
        totals.set(l.name, [sum_[0] + Number(l.quantity), sum_[1] + Number(l.value)]);
      }
    }
    return [...totals].map(([name, [quantity, value]]) => [name, short(quantity.toFixed(3)), money(value.toFixed(2))]);
  };

  const detailed = async () => {
    const nodes = [el("h1", {}, "Situația detaliată a comenzilor")];
    for (const r of rows) {
      const data = await book("GET", `/orders/${r.id}`);
      nodes.push(el("h2", {}, `${r.number} din ${roDate(r.date)} - ${r.partner_name}${r.delivery ? `, livrare ${roDate(r.delivery)}` : ""}${r.days_late ? `, întârziere ${r.days_late} zile` : ""}`),
        table(["Articol", "UM", "Cantitate comandată", "Preț unitar", "Valoare", "Facturat"], data.lines.map((l) => [l.name, l.unit, short(l.quantity), money(short(l.price, 2)), money(l.value), short(l.invoiced, 0)])),
        el("p", {}, `Valoare: ${money(r.total)} | Nefacturat: ${money(r.uninvoiced)}`));
    }
    printSheet(...nodes);
  };
  // An estimate: what the order brings against what its consumptions cost.
  const estimate = async () => {
    const costs = [];
    for (const c of view.consumptions) {
      const [last] = await book("GET", `/last-receipts${query({ item: c.item })}`);
      const price = Number(last?.price ?? 0);
      costs.push({ ...c, price, value: price * Number(c.quantity) });
    }
    const cost = costs.reduce((s, c) => s + c.value, 0);
    printSheet(el("h1", {}, `Antecalculație / deviz - comanda ${view.number} din ${roDate(view.date)}`), el("p", {}, `${app.firm.name} | ${view.partner_name}`),
      el("h2", {}, "Lucrări și produse"), table(lineHead.slice(0, 6), lineRows().map((r) => r.slice(0, 6))),
      el("h2", {}, "Materiale consumate, la ultimul preț de intrare"), table(["Articol", "UM", "Cantitate", "Preț", "Valoare"],
        costs.map((c) => [c.name, c.unit, short(c.quantity), money(c.price.toFixed(2)), money(c.value.toFixed(2))])),
      el("p", {}, `Valoare fără TVA: ${money(view.value)} | Cost materiale: ${money(cost.toFixed(2))} | Diferență: ${money((Number(view.value) - cost).toFixed(2))}`));
  };
  const orderFile = async () => {
    await saveFile(`/api/companies/${app.firm.code}/orders/${view.id}/xml`, `comanda-${view.number}.xml`);
  };
  const importFile = el("input", { type: "file", accept: ".xml", "aria-label": "Fișier de comandă", onchange: guarded(async (event) => {
    const [picked] = event.target.files;
    if (!picked) return;
    state.id = await api("POST", `/api/companies/${app.firm.code}/order-files`, picked);
    state.direction = (await book("GET", `/orders/${state.id}`)).direction;
    await reload();
    say("Comanda a fost importată");
  }) });

  // The columns of the reference program, then the delay and what is left to invoice.
  const list = grid([{ title: "Tip comandă", show: () => kindName, hint: "Se alege la Filtre >>: Ieșire = de la clienți, Intrare = la furnizori" }, text("Nr. comandă", "number"), date("Data", "date"), text("Cod", "partner_code"), text("Partener", "partner_name"),
    text("Valuta", "currency"), amount("Valoare", (r) => r.value), amount("Total", (r) => r.total), amount("TVA", (r) => r.vat),
    { title: "Data livrării", show: (r) => dateShown(r.delivery), hint: deliveryHint }, { title: "Data închiderii", show: (r) => dateShown(r.closed), hint: closedHint },
    { title: "Consumuri", num: true, show: (r) => (r.consumptions ? money(r.consumption_value) : "") }, text("Informații suplimentare", "notes"),
    text("Zile întârziere", "days_late"), amount("Nefacturat", (r) => r.uninvoiced)], rows, {
    selected: (r) => r.id === state.id,
    onselect: (r) => { if (state.id !== r.id) { state.id = r.id; reload(); } },
  });
  show(root, "Comenzi",
    period((read) => {
      Object.assign(state, { direction: read.direction, open: read.open });
      return reload();
    },
      choice("Tip comandă", "direction", [["out", "Ieșire (de la clienți)"], ["in", "Intrare (la furnizori)"]], state.direction),
      choice("Stare", "open", [["true", "Active"], ["false", "Închise"], ["", "Toate"]], state.open)),
    el("div", { class: "bar" },
      button("_Adaug", () => header(null)), button("_Modific", need(() => header(view))),
      button("_Șterg", need(async () => { if (!await ask(`Ștergeți comanda ${view.number}?`)) return; await book("DELETE", `/orders/${view.id}`); await reload(); })),
      ...(state.direction === "out" ? [button("Generare factură", need(invoice))] : []),
      button("Tipărire comandă", need(titled)),
      button("Ofertă / proformă", need(() => printed("Factură proformă", true, false))),
      ...(state.direction === "out" ? [button("Cu consumuri", need(() => printed("Comanda", true, true))), button("Doar consumuri", need(() => printed("Consumuri comanda", false, true)))] : []),
      button("Situație", () => printSheet(el("h1", {}, "Situația comenzilor"), table(statusHead, statusCells()))),
      button("Situație detaliată", detailed),
      ...(state.direction === "out" ? [button("Deviz", need(estimate))] : []),
      button("Fișier XML", need(orderFile)),
      el("label", {}, "Import comandă (XML)", fileField(importFile)),
      button("Situație pe articole", async () => printSheet(el("h1", {}, "Comenzi pe articole"), table(["Articol", "Cantitate", "Valoare"], await byItem()))),
      button("Situație pe parteneri", () => {
        const names = [...new Set(rows.map((r) => r.partner_name))];
        printSheet(el("h1", {}, "Comenzi pe parteneri"), table(["Partener", "Total"], names.map((n) => [n, money(sum(rows.filter((r) => r.partner_name === n), (r) => r.total))])));
      })),
    holder, list,
    el("div", {}, el("h2", {}, "Liniile comenzii"), el("div", { class: "bar" }, button("Adaug _linie", need(() => editLine(null))),
        button("Modific linia", () => (line ? editLine(line) : say("Selectați o linie", true))),
        button("Șterg linia", async () => { if (!line) return say("Selectați o linie", true); await book("DELETE", `/orders/${view.id}/lines/${line.id}`); await reload(); })),
      grid([{ title: "Tip", show: (l) => itemTypes.find((t) => t.code === (l.item_type ?? items.find((i) => i.id === l.item)?.item_type))?.name ?? "" },
        { title: "Gestiune", show: (l) => nameOf(warehouses, l.warehouse) }, text("Denumire", "name"), text("Cod", "code"), text("UM", "unit"),
        { title: "TVA %", num: true, show: (l) => short(l.rate) }, { title: "Cantitate", num: true, show: (l) => short(l.quantity) }, { title: "Preț unitar", num: true, show: (l) => money(short(l.price, 2)) },
        amount("Valoare", (l) => l.value), amount("Total", (l) => l.total), amount("TVA", (l) => l.vat),
        { title: "Data livrării", show: (l) => dateShown(l.delivery) }, { title: "Data închiderii", show: (l) => dateShown(l.closed) }, { title: "Facturat", num: true, show: (l) => short(l.invoiced) },
        // What an imported order says beyond that, and the invoice takes over.
        ...(activities.length ? [{ title: "Activitate", show: (l) => nameOf(activities, l.activity) }] : []),
        ...(state.direction === "in" ? [{ title: "Preț vânzare", num: true, show: (l) => (l.sale_price ? money(short(l.sale_price, 2)) : "") }] : []),
        text("Informații suplimentare", "notes")],
      view?.lines ?? [], { remember: (l) => { line = l; } })),
      ...(view && state.direction === "out" ? [el("h2", {}, "Consumuri"),
        el("div", { class: "bar" }, button("Adaug consum", () => editConsumption(null)),
          button("Modific consum", () => (consumption ? editConsumption(consumption) : say("Selectați un consum", true))),
          button("Șterg consum", async () => { if (!consumption) return say("Selectați un consum", true); await book("DELETE", `/orders/${view.id}/consumptions/${consumption.id}`); await reload(); })),
        grid([text("Articol", "name"), text("UM", "unit"), { title: "Cantitate", num: true, show: (c) => short(c.quantity) }], view.consumptions, { remember: (c) => { consumption = c; } })] : []));
}

/* Contracts */

const recurrences = [["monthly", "Lunar"], ["index", "Lunar cu index"], ["index:9", "Lunar cu index 9%"], ["index:11", "Lunar cu index 11%"], ["quarterly", "Trimestrial"], ["halfyearly", "Semestrial"], ["yearly", "Anual"]];
// "Lunar cu index 9%" and "11%" are the index recurrence with that VAT rate.
const recurrenceOf = (t) => (t.recurrence === "index" && ["9", "11"].includes(short(t.vat ?? "")) ? `index:${short(t.vat)}` : t.recurrence);

async function contracts(root) {
  const state = (app.contracts ??= { tab: "list", month: newDate().slice(0, 7), id: null, type: null });
  const [types, list, customers, activities] = await Promise.all(["/contract-types", "/contracts", "/customers", "/groups/activities"].map((p) => book("GET", p)));
  const [itemTypes, items, warehouses] = await Promise.all(["/item-types", "/items", "/warehouses"].map((p) => book("GET", p)));
  const sold = itemTypes.filter((t) => t.sellable);
  const holder = el("div");
  const reload = () => open("contracts");
  const tabs = tabBar([["list", "Contracte"], ["generate", "Generare facturi"], ["types", "Tipuri de contracte"]], state.tab, (key) => { state.tab = key; return reload(); });
  const typeOf = (id) => types.find((t) => t.id === id);
  const customer = (id) => customers.find((c) => c.id === id)?.name ?? "";

  const editType = (existing) => {
    const t = existing ?? { name: "", recurrence: "monthly", currency: "", unlimited: false, penalty: "0.0000", due_days: 0, income_account: "706", penalty_account: "7581", advance_account: "419", rate_text: "", unit: "BUC", price: "0.0000", vat: "21.00" };
    const form = panel(holder, null, [
      field("Denumire", "name", t.name, { required: true }), choice("Recurență", "recurrence", recurrences, recurrenceOf(t)), field("Moneda", "currency", t.currency, { placeholder: "lei" }),
      check("Durată nedeterminată", "unlimited", t.unlimited), field("Penalizări %/zi", "penalty", short(t.penalty, 0)), check("Penalizări la valoarea fără TVA", "penalty_net", t.penalty_net), field("Zile scadență", "due_days", String(t.due_days), { type: "number", min: "0" }),
      field("Cont credit", "income_account", t.income_account, { list: "account-list", required: true }), field("Cont penalizări", "penalty_account", t.penalty_account ?? "", { list: "account-list" }),
      field("Cont avans", "advance_account", t.advance_account ?? "", { list: "account-list" }), field("Explicație rată pt. factură", "rate_text", t.rate_text),
      field("UM", "unit", t.unit), field("Preț unitar (index)", "price", short(t.price, 2)), field("TVA %", "vat", short(t.vat)),
      ...(activities.length ? [lookup("Activitate", "activity", activities, t.activity)] : []),
    ], async (v) => {
      const [recurrence] = v.recurrence.split(":");
      await book(existing ? "PUT" : "POST", existing ? `/contract-types/${existing.id}` : "/contract-types", {
        name: v.name, recurrence, currency: v.currency, unlimited: v.unlimited, penalty: raw(v.penalty), penalty_net: v.penalty_net, due_days: Number(v.due_days || 0),
        income_account: v.income_account, penalty_account: v.penalty_account || null, advance_account: v.advance_account || null,
        rate_text: v.rate_text, unit: v.unit, price: raw(v.price), vat: v.vat || null, activity: idOrNull(v.activity ?? ""),
      });
      await reload();
      say("Salvat");
    });
    form.querySelector("[name=recurrence]").addEventListener("change", (e) => {
      const [, vat] = e.target.value.split(":");
      if (vat) form.querySelector("[name=vat]").value = vat;
    });
  };

  const editContract = (existing) => {
    // The reference program numbers the contracts itself; here the number is proposed and can be changed.
    const next = String(Math.max(0, ...list.map((x) => Number(x.number) || 0)) + 1);
    const c = existing ?? { contract_type: types[0]?.id, number: next, partner: null, advance: "0.00", value: "0.00", installments: 12, amount: "0.00", start: newDate(), closed: false, notes: "", lines: [] };
    const content = el("tbody");
    // The lines of the invoice with the columns of the reference program; an article brings the rest.
    const addRow = (l = { name: "", unit: "BUC", quantity: "1", price: "", rate: "21" }) => {
      const typed_ = (key, props = {}) => small(`Conținut ${key}`, String(l[key] ?? ""), { "data-key-name": key, ...props });
      const listed = (key, rows, value) => el("select", { "aria-label": `Conținut ${key}`, "data-key-name": key },
        ...[["", ""], ...rows].map(([v, t, record]) => el("option", { value: v, selected: v === String(value ?? ""), ...optionData(record) }, t)));
      const offered = (type) => items.filter((i) => i.item_type === type && (!i.blocked || i.id === l.item)).map((i) => [String(i.id), `${i.code} ${i.name}`, i]);
      const type = listed("item_type", sold.map((t) => [t.code, t.name]), l.item_type);
      const article = listed("item", offered(l.item_type), l.item);
      const cells = { name: typed_("name"), unit: typed_("unit", { list: "unit-list" }), rate: typed_("rate"), quantity: typed_("quantity"), price: typed_("price"), account: typed_("account", { list: "account-list" }) };
      type.addEventListener("change", () => article.replaceChildren(...[["", ""], ...offered(type.value)].map(([v, t, record]) => el("option", { value: v, ...optionData(record) }, t))));
      article.addEventListener("change", () => {
        const chosen = items.find((i) => i.id === Number(article.value));
        if (!chosen) return;
        cells.name.value = chosen.name;
        cells.unit.value = chosen.unit;
        cells.rate.value = short(chosen.vat);
        cells.account.value = sold.find((t) => t.code === chosen.item_type)?.income_account ?? "";
        if (!cells.price.value) cells.price.value = short(chosen.price, 2);
      });
      content.append(el("tr", {}, ...[type, listed("warehouse", warehouses.map((w) => [String(w.id), w.name]), l.warehouse), cells.name, article,
        cells.unit, cells.rate, cells.quantity, cells.price, cells.account].map((node) => el("td", {}, node))));
    };
    for (const l of c.lines) addRow({ ...l, quantity: short(l.quantity), price: short(l.price, 2), rate: short(l.rate) });
    const currencyOf = (id) => typeOf(Number(id))?.currency || "lei";
    const form = panel(holder, null, [
      choice("Tip contract", "contract_type", types.map((t) => [String(t.id), t.name]), String(c.contract_type)),
      hinted(field("Moneda", "currency_shown", currencyOf(c.contract_type), { readonly: true }), "Se stabilește la Tipuri de contracte"),
      field("Număr", "number", c.number), must(lookup("Client", "partner", customers, c.partner)),
      field("Avans", "advance", c.advance), field("Valoare", "value", c.value), field("Nr. rate", "installments", String(c.installments), { type: "number", min: "0", required: !typeOf(c.contract_type)?.unlimited }),
      hinted(field("Rata", "amount", c.amount), "Se calculează: (Valoare − Avans) / Nr. rate, iar ultima rată ia diferența. Se scrie de mână numai fără Valoare sau la durată nedeterminată"),
      field("Data început", "start", c.start, { type: "date", required: true }), check("Închis", "closed", c.closed),
      field("Informații suplimentare", "notes", c.notes),
      el("div", { class: "wide" }, el("p", { class: "note" }, "Conținut factură (opțional)"), el("table", { class: "content-lines" },
        el("thead", {}, el("tr", {}, ...["Tip", "Gestiune", "Denumire", "Cod", "UM", "TVA %", "Cantitate", "Preț", "Cont"].map((t) => el("th", {}, t)))), content),
      button("Adaug linie", () => addRow())),
    ], async (v) => {
      const lines = [...content.rows].map((tr) => Object.fromEntries([...tr.querySelectorAll("[data-key-name]")].map((i) => [i.dataset.keyName, i.value.trim()])))
        .filter((l) => l.name).map((l) => ({ name: l.name, unit: l.unit, quantity: raw(l.quantity), price: raw(l.price), rate: l.rate || null,
          item_type: l.item_type || null, warehouse: idOrNull(l.warehouse), item: idOrNull(l.item), account: l.account || null }));
      const body = { contract_type: Number(v.contract_type), number: v.number, partner: Number(v.partner), advance: typed(v.advance), value: typed(v.value), installments: Number(v.installments || 0), amount: typed(v.amount), start: v.start, closed: v.closed, notes: v.notes, lines };
      state.id = await book(existing ? "PUT" : "POST", existing ? `/contracts/${existing.id}` : "/contracts", body) ?? existing.id;
      await reload();
      say("Contractul a fost salvat");
    });
    // The instalment as the program will plan it: what the value leaves after the advance.
    const input = (name) => form.querySelector(`[name=${name}]`);
    const share = () => {
      const count = Number(input("installments").value);
      const value = cents(typed(input("value").value));
      if (!count || !value || typeOf(Number(input("contract_type").value))?.unlimited) return;
      input("amount").value = (Math.round((value - cents(typed(input("advance").value))) / count) / 100).toFixed(2);
    };
    for (const name of ["advance", "value", "installments"]) input(name).addEventListener("input", share);
    input("contract_type").addEventListener("change", () => {
      input("currency_shown").value = currencyOf(input("contract_type").value);
      input("installments").required = !typeOf(Number(input("contract_type").value))?.unlimited;
      share();
    });
  };

  if (state.tab === "types") {
    const chosen = () => typeOf(state.type);
    const yes = (value) => (value ? String(value) : "");
    const column = (title, key, show_) => ({ title, key, show: show_ ?? ((t) => t[key] ?? "") });
    const grid_ = grid([column("Denumire", "name"), column("Recurență", "recurrence", (t) => recurrences.find(([code]) => code === recurrenceOf(t))?.[1] ?? ""),
      column("Moneda", "currency", (t) => t.currency || "lei"), column("Durată", "unlimited", (t) => (t.unlimited ? "Nelimitată" : "Fixă")),
      column("Penalizări %/zi", "penalty", (t) => (Number(t.penalty) ? short(t.penalty) : "")), column("Zile scad.", "due_days", (t) => yes(t.due_days)),
      column("Cont credit", "income_account"), column("Cont penalizări", "penalty_account"), column("Cont avans", "advance_account"), column("Explicație rată pt. factură", "rate_text"),
      ...(activities.length ? [column("Activitate", "activity", (t) => nameOf(activities, t.activity))] : []),
      column("UM", "unit"), column("Preț unitar", "price", (t) => (Number(t.price) ? money(short(t.price, 2)) : "")), column("TVA %", "vat", (t) => short(t.vat ?? ""))], types,
    { selected: (t) => t.id === state.type, remember: (t) => { state.type = t.id; } });
    show(root, "Contracte", tabs,
      el("div", { class: "bar" }, button("_Adaug", () => editType(null)),
        button("_Modific", () => (chosen() ? editType(chosen()) : say("Selectați un tip de contract", true))),
        button("_Șterg", async () => {
          const type = chosen();
          if (!type) return say("Selectați un tip de contract", true);
          if (!await ask(`Ștergeți tipul de contract „${type.name}”?`)) return;
          await book("DELETE", `/contract-types/${type.id}`);
          await reload();
        })),
      holder, grid_);
    return;
  }

  if (state.tab === "list") {
    const chosen = list.find((c) => c.id === state.id);
    const rates = chosen ? await book("GET", `/contracts/${chosen.id}/installments`) : [];
    const grid_ = grid([text("Nr. contract", "number"), { title: "Tip contract", show: (c) => typeOf(c.contract_type)?.name ?? "" },
      { title: "Moneda", show: (c) => typeOf(c.contract_type)?.currency || "lei" }, { title: "Client", show: (c) => customer(c.partner) },
      amount("Avans", (c) => c.advance), amount("Valoare", (c) => c.value), { title: "Nr. rate", num: true, show: (c) => c.installments }, amount("Rata", (c) => c.amount),
      date("Data început", "start"), flag("Închis", "closed"), text("Informații suplimentare", "notes")], list,
    { selected: (c) => c.id === state.id, onselect: (c) => { if (state.id !== c.id) { state.id = c.id; reload(); } } });
    show(root, "Contracte", tabs,
      el("div", { class: "bar" }, button("_Adaug", () => (types.length ? editContract(null) : say("Adăugați întâi un tip de contract", true))),
        button("_Modific", () => (chosen ? editContract(chosen) : say("Selectați un contract", true))),
        button("_Șterg", async () => { if (!chosen || !await ask(`Ștergeți contractul ${chosen.number}?`)) return; await book("DELETE", `/contracts/${chosen.id}`); await reload(); })),
      holder, grid_,
      ...(chosen ? rateTable(rates, reload) : []));
    return;
  }

  let due = state.loaded ? await book("POST", "/installments/due", { month: state.month }) : [];
  // Every instalment starts ticked; a meter contract waits for its reading.
  const inputs = new Map(due.filter((r) => !r.document).map((r) => [r.id, {
    tick: tickBox(`Preluat ${r.contract_number} ${r.number}`, r.recurrence !== "index" || r.advance), date: small(`Data facturii ${r.id}`, r.date, { type: "date" }), due: small(`Scadență ${r.id}`, "", { type: "date" }),
    previous: small(`Index precedent ${r.id}`, r.previous_index ? short(r.previous_index) : ""), current: small(`Index curent ${r.id}`, ""), rate: small(`Curs ${r.id}`, ""),
  }]));
  for (const i of inputs.values()) i.current.addEventListener("input", () => { i.tick.checked = Boolean(i.current.value.trim()); });
  const head = ["Contract", "Client", "Rata", "Data ratei", "Suma", "Factura", "Data facturii", "Scadență", "Index precedent", "Index curent", "Curs", "Preluat"];
  const cells = due.map((r) => {
    const i = inputs.get(r.id);
    const index = r.recurrence === "index" && !r.advance;
    return [r.contract_number, r.partner, r.advance ? "avans" : r.number, roDate(r.date), `${money(r.amount)} ${r.currency}`,
      r.invoice ? button(`Vizualizare ${r.invoice}`, async () => { app.documents.out.id = r.document; await open("sales"); }) : "",
      i?.date ?? "", i?.due ?? "", i && index ? i.previous : "", i && index ? i.current : "", i && r.currency ? i.rate : "", i?.tick ?? (r.printed ? "tipărită" : "")];
  });
  const month = field("Luna", "month", state.month, { type: "month", onchange: (e) => { state.month = e.target.value; } });
  const allDate = field("Modifică data facturilor", "all", "", { type: "date", onchange: (e) => { for (const i of inputs.values()) i.date.value = e.target.value; } });
  show(root, "Contracte", tabs,
    el("div", { class: "bar" }, month, button("_Actualizare", () => { state.loaded = true; return reload(); }), allDate,
      button("Generare facturi", async () => {
        const chosen = due.filter((r) => inputs.get(r.id)?.tick.checked).map((r) => {
          const i = inputs.get(r.id);
          return { installment: r.id, date: i.date.value || null, due: i.due.value || null, previous_index: i.previous.value ? raw(i.previous.value) : null,
            current_index: i.current.value ? raw(i.current.value) : null, rate: i.rate.value ? raw(i.rate.value) : null };
        });
        if (!chosen.length) return say("Bifați ratele de facturat", true);
        const made = await book("POST", "/installments/invoices", chosen);
        await reload();
        say([`Facturi generate: ${made.documents.length}`, ...made.warnings].join("\n"));
      }, { class: "main", disabled: !inputs.size }),
      button("Tipărire facturi netipărite", async () => {
        const unprinted = due.filter((r) => r.document && !r.printed);
        if (!unprinted.length) return say("Nu sunt facturi netipărite", true);
        const pages = [];
        for (const r of unprinted) {
          const data = await book("GET", `/documents/${r.document}`);
          pages.push(el("h1", {}, `Factura ${data.document.number} din ${roDate(data.document.date)}`), el("p", {}, `${app.firm.name} către ${data.document.partner_name}`),
            table(["Denumire", "UM", "Cantitate", "Preț unitar", "Valoare", "TVA"], data.lines.map((l) => [l.name, l.unit, short(l.quantity), money(short(l.price, 2)), money(l.value), money(l.vat)])),
            el("p", {}, `Total de plată: ${money(data.document.total)} lei`));
        }
        printSheet(...pages);
        await book("POST", "/installments/printed", { ids: unprinted.map((r) => r.id) });
        await reload();
      })),
    table(head, cells));
}

/** The table "Rate" of a contract, in the order of the reference program. */
function rateTable(rates, reload) {
  let selected = null;
  const day = (value) => (value ? roDate(value) : "");
  // A meter contract shows its readings and what was used between them.
  const read = (value) => (value ? short(value) : "");
  const used = (r) => (r.current_index ? short((Number(r.current_index) - Number(r.previous_index ?? "0")).toFixed(3)) : "");
  const meter = rates.some((r) => r.current_index);
  const penaltyDay = field("Penalități până la", "penalty_day", iso(today), { type: "date" });
  return [el("h2", {}, "Rate"),
    el("div", { class: "bar" }, button("Șterg rata selectată", async () => {
      if (!selected) return say("Selectați o rată", true);
      if (!await ask(`Ștergeți rata din ${roDate(selected.date)}?`)) return;
      await book("DELETE", `/installments/${selected.id}`);
      await reload();
    }), penaltyDay, button("Înregistrez penalitatea", async () => {
      if (!selected) return say("Selectați o rată", true);
      const made = await book("POST", `/installments/${selected.id}/penalty`, { date: penaltyDay.querySelector('[name="penalty_day"]').value });
      await reload();
      say(`S-a înregistrat ${made.debit} = ${made.credit}, ${money(made.amount)} lei`);
    }, { title: "Venitul se înregistrează când penalitatea este certă, nu la încasare. Nota se poate șterge din Articole contabile" })),
    grid([{ title: "Tip", show: (r) => (r.advance ? "Avans" : "Rată") }, { title: "Luna", num: true, show: (r) => Number(r.date.slice(5, 7)) }, { title: "An", num: true, show: (r) => r.date.slice(0, 4) },
      amount("Valoare", (r) => r.amount), date("Data", "date"), { title: "Scadența", show: (r) => day(r.due) }, { title: "Nr. factură", show: (r) => r.invoice ?? "" },
      { title: "Valoare facturată", num: true, show: (r) => (r.invoiced ? money(r.invoiced) : "") }, { title: "Zile pen.", num: true, show: (r) => r.late_days || "" },
      { title: "Valoare pen.", num: true, show: (r) => (Number(r.penalty) ? money(r.penalty) : "") }, { title: "Pen. înregistrată", num: true, show: (r) => (Number(r.penalty_booked) ? money(r.penalty_booked) : "") }, { title: "Încasat", num: true, show: (r) => (Number(r.collected) ? money(r.collected) : "") },
      ...(meter ? [{ title: "Index precedent", num: true, show: (r) => read(r.previous_index) }, { title: "Index curent", num: true, show: (r) => read(r.current_index) },
        { title: "Consum", num: true, show: used }] : []),
      // The reference program has this column; nothing is typed for a single rate here.
      { title: "Informații suplimentare", show: () => "" }], rates, { remember: (r) => { selected = r; } })];
}

/* Deferred expenses and income */

/** The same day some months later, or the last day of a shorter month. */
function monthsLater(day, months) {
  const [y, m, d] = day.split("-").map(Number);
  const last = new Date(y, m + months, 0);
  return iso(new Date(y, m - 1 + months, Math.min(d, last.getDate())));
}
const monthIndex = (day) => Number(day.slice(0, 4)) * 12 + Number(day.slice(5, 7));

/** The end of a schedule follows its start and its number of months. */
function followEnd(form) {
  const input = (name) => form.querySelector(`[name=${name}]`);
  const end = () => {
    const months = Number(input("months").value);
    if (input("start").value && months > 0 && months <= 600) input("stop").value = monthsLater(input("start").value, months - 1);
  };
  input("start").addEventListener("change", end);
  input("months").addEventListener("input", end);
  return end;
}

/** Proposes the end, the months and what is left of a new schedule. What is typed stays.
 * Left are the months from the month of work on, as the closing of each month takes one, the first
 * month whole: a schedule that starts in that month or later is offered whole. */
function proposeDeferral(form) {
  const input = (name) => form.querySelector(`[name=${name}]`);
  const own = new Set();
  const months = () => Number(input("months").value);
  const left = () => {
    const start = input("start").value;
    if (!start || !months()) return;
    const rest = app.closing ? monthIndex(start) + months() - monthIndex(app.closing.month) : months();
    if (!own.has("months_left")) input("months_left").value = String(Math.max(0, Math.min(months(), rest)));
    const value = cents(typed(input("value").value));
    if (!own.has("value_left")) input("value_left").value = input("value").value ? (Math.round(value * Number(input("months_left").value) / months()) / 100).toFixed(2) : "";
  };
  // A new start begins with a year again; this runs before the end is worked out.
  input("start").addEventListener("change", () => { input("months").value = "12"; });
  const end = followEnd(form);
  input("start").addEventListener("change", left);
  input("months").addEventListener("input", left);
  input("stop").addEventListener("change", () => {
    const [start, stop] = [input("start").value, input("stop").value];
    if (start && stop >= start) input("months").value = String(monthIndex(stop) - monthIndex(start) + 1);
    left();
  });
  input("value").addEventListener("input", left);
  input("months_left").addEventListener("input", () => { own.add("months_left"); left(); });
  input("value_left").addEventListener("input", () => own.add("value_left"));
  if (!input("stop").value) end();
  left();
}

/** Says what the two "rămasă" are and, as they are typed, what the closing of each month will take.
 * Comes after what fills them, so that it reads the new values. */
function tellLeft(form) {
  const input = (name) => form.querySelector(`[name=${name}]`);
  const rule = form.querySelector("[data-rule]"), result = form.querySelector("[data-left]");
  const tell = () => {
    rule.textContent = `Durata rămasă și Valoarea rămasă: lunile și suma care nu au fost încă trecute pe ${input("kind").value === "income" ? "venituri" : "cheltuieli"}. Se propun cele de după ultima lună închisă; schimbați-le numai pentru o sumă începută în alt program.`;
    const months = Number(input("months").value);
    // Empty boxes mean the whole duration and value.
    const rest = input("months_left").value === "" ? months : Number(input("months_left").value);
    const value = input("value_left").value || input("value").value;
    if (!months) result.textContent = "";
    else if (!rest) result.textContent = "Închiderea de lună nu mai are nimic de trecut. Dacă suma nu a fost trecută, scrieți durata și valoarea rămasă.";
    else result.textContent = `${rest === 1 ? "Rămâne 1" : `Rămân ${rest}`} din ${counted(months, "lună", "luni")}${value ? `, câte ${money((Math.trunc(cents(typed(value)) / rest) / 100).toFixed(2))} lei pe lună` : ""}.`;
  };
  for (const type of ["input", "change"]) form.addEventListener(type, tell);
  tell();
}

const deferralKinds = { expense: "Cheltuială în avans", income: "Venit în avans" };

async function deferrals(root) {
  const rows = await book("GET", "/deferrals");
  const activities = await book("GET", "/groups/activities");
  const state = (app.deferralFilter ??= { kind: "" });
  // An entry is over when nothing of its value is left.
  const over = (r) => r.months_left === 0 || !Number(r.value_left);
  const shown = rows.filter((r) => (!state.kind || r.kind === state.kind) && (!state.from || r.stop >= state.from) && (!state.to || r.start <= state.to)
    && (!state.running || !over(r)) && (!state.over || over(r)));
  const holder = el("div");
  const reload = () => open("deferrals");
  let chosen = null;
  const edit = (existing) => {
    const d = existing ?? app.deferral ?? { kind: "expense", number: "", start: newDate(), stop: "", months: 12, account: "471", counterpart: "", value: "", months_left: null, value_left: null, notes: "" };
    app.deferral = null;
    const form = panel(holder, null, [
      choice("Cheltuială / Venit", "kind", Object.entries(deferralKinds), d.kind),
      field("Nr. doc.", "number", d.number), field("De la data", "start", d.start, { type: "date", required: true }), field("Până la data", "stop", d.stop ?? "", { type: "date" }),
      field("Durata (luni)", "months", String(d.months), { type: "number", min: "1", required: true }), field("Cont", "account", d.account, { list: "account-list", required: true }),
      field("Cont corespondent", "counterpart", d.counterpart, { list: "account-list", required: true }), field("Valoare", "value", d.value),
      field("Durata rămasă (luni)", "months_left", String(d.months_left ?? ""), { type: "number", min: "0" }),
      field("Valoare rămasă", "value_left", d.value_left ?? ""), field("Explicație", "notes", d.notes),
      el("p", { class: "note wide", "data-rule": "" }), el("p", { class: "wide", role: "status", "data-left": "" }),
      ...(activities.length ? [lookup("Activitate", "activity", activities, d.activity)] : []),
    ], async (v) => {
      await book(existing ? "PUT" : "POST", existing ? `/deferrals/${existing.id}` : "/deferrals", {
        kind: v.kind, number: v.number, start: v.start, stop: v.stop || null, months: Number(v.months), account: v.account, counterpart: v.counterpart,
        value: typed(v.value), months_left: v.months_left === "" ? null : Number(v.months_left), value_left: v.value_left ? typed(v.value_left) : null, notes: v.notes,
        activity: idOrNull(v.activity ?? ""),
      });
      await reload();
      say("Salvat");
    });
    form.querySelector("[name=kind]").addEventListener("change", (e) => { form.querySelector("[name=account]").value = e.target.value === "expense" ? "471" : "472"; });
    // A recorded schedule keeps what was booked from it, and its end still follows its months.
    if (existing) followEnd(form);
    else proposeDeferral(form);
    tellLeft(form);
  };
  const head = ["Cheltuială / Venit", "Nr. doc.", "De la data", "Până la data", "Durata (luni)", "Cont", "Cont corespondent", "Valoare", "Durata răm. (luni)",
    "Valoare rămasă", "Suma lunară", "Valoarea înregistrată", "Explicație"];
  const cells = (list) => list.map((d) => [deferralKinds[d.kind], d.number, roDate(d.start), roDate(d.stop), d.months, d.account, d.counterpart,
    money(d.value), d.months_left, money(d.value_left), money(d.monthly), money(d.posted), d.notes]);
  // The key puts "Durata rămasă (luni)" under its shorter title, so that it is typed in the row.
  const list = grid([...head.map((title, i) => ({ title, key: title === "Durata răm. (luni)" ? "months_left" : undefined, show: (d) => cells([d])[0][i] })),
    ...(activities.length ? [{ title: "Activitate", show: (d) => activities.find((a) => a.id === d.activity)?.name ?? "" }] : [])], shown, { remember: (d) => { chosen = d; } });
  const filter = choice("Fel", "kind", [["", "Toate"], ["expense", "Cheltuieli"], ["income", "Venituri"]], state.kind);
  filter.addEventListener("change", (e) => { state.kind = e.target.value; reload(); });
  const further = [field("De la", "from", state.from ?? "", { type: "date" }), field("până la", "to", state.to ?? "", { type: "date" }),
    check("Numai neîncheiate", "running", state.running), check("Numai încheiate", "over", state.over)];
  for (const node of further) {
    node.addEventListener("change", (e) => {
      state[e.target.name] = e.target.type === "checkbox" ? e.target.checked : e.target.value;
      reload();
    });
  }
  show(root, "Cheltuieli / venituri în avans",
    el("div", { class: "bar" }, filter, ...further, button("_Adaug", () => edit(null)),
      button("_Modific", () => (chosen ? edit(chosen) : say("Selectați o înregistrare", true))),
      button("_Șterg", async () => { if (!chosen || !await ask(`Ștergeți ${chosen.number}?`)) return; await book("DELETE", `/deferrals/${chosen.id}`); await reload(); }),
      button("_Tipărire", () => printSheet(...["expense", "income"].flatMap((kind) => {
        const group = shown.filter((d) => d.kind === kind);
        return group.length ? [el("h1", {}, kind === "expense" ? "Cheltuieli în avans" : "Venituri în avans"),
          el("p", {}, app.firm.name), table(head.slice(1), cells(group).map((c) => c.slice(1)))] : [];
      })))),
    holder, list);
  if (app.deferral) edit(null);
}

/** The deferral step of the month closing. */
export async function deferralStep(note, reload) {
  const state = await book("GET", "/deferral-closing");
  if (!state.due && !state.done) return null;
  return el("div", {},
    el("span", {}, "Înregistrare cheltuieli / venituri în avans", el("br"), el("small", { class: "note" }, state.done ? "Validat" : "De validat")),
    button("Validez", async () => { await book("POST", "/deferral-closing", {}); await reload(); }, { disabled: state.done }),
    button("N.C.", async () => note.replaceChildren(el("h2", {}, "Nota contabilă"), grid([date("Data", "date"), text("Cont debit", "debit"), text("Cont credit", "credit"),
      amount("Suma", (e) => e.amount), text("Explicație", "explanation")], await book("GET", "/deferral-closing/entries"))), { disabled: !state.done }),
    button("Devalidez", async () => { await book("DELETE", "/deferral-closing"); await reload(); }, { disabled: !state.done }));
}

/** "Situație comenzi": the lines of the orders of the period, with the filters of the reference program. */
async function orderStatus(root) {
  const span = spanOf(root);
  const state = (app.orderStatus ??= { direction: "out" });
  const all = await book("GET", `/order-status${query({ direction: state.direction, from: span.from, to: span.to })}`);
  const out = state.direction === "out";
  const partner = out ? "Client" : "Furnizor";
  // Each list: its label and what its first entry says.
  const filters = [
    ["partner", partner, out ? "Toți clienții" : "Toți furnizorii", (r) => r.partner],
    ["agent", "Agent", "Toți agenții", (r) => r.agent],
    ["group", "Grupa art.", "Toate grupele art.", (r) => r.group],
    ["warehouse", "Gestiune", "Toate gestiunile", (r) => r.warehouse],
    ["item_type", "Tip articol", "Toate tipurile", (r) => r.item_type],
    ["name", "Articol", "Toate articolele", (r) => r.name],
  ];
  const states = [["open", "Active"], ["closed", "Închise"]];
  const issues = [["invoiced", "Facturate"], ["waiting", "Nefacturate"]];
  const rows = all.filter((r) => filters.every(([key, , , read]) => !state[key] || read(r) === state[key])
    && (!state.state || (state.state === "closed") === Boolean(r.closed))
    && (!state.issued || (state.issued === "invoiced") === Boolean(r.invoices)));
  const reload = () => open("orderStatus");
  const lists = filters.map(([key, label, first, read]) => {
    const found = [...new Set(all.map(read).filter(Boolean))].sort((a, b) => a.localeCompare(b, "ro"));
    const node = pick(label, key, first, found.map((o) => [o, o]), state[key]);
    if (key === "name" || key === "partner") noteNames(node, key === "name" ? "/items" : out ? "/customers" : "/suppliers");
    return node;
  });
  const direction = choice("Comenzi", "direction", [["out", "Comenzi de la clienți"], ["in", "Comenzi la furnizori"]], state.direction);
  direction.classList.add("bare");
  direction.firstChild.replaceWith(el("span", { class: "sr" }, "Comenzi"));
  const bar = periodOf(root, reload, direction, ...lists, pick("Stare", "state", "Toate stările", states, state.state), pick("Facturare", "issued", "Facturate și nefacturate", issues, state.issued));
  bar.querySelector(".lists").addEventListener("change", guarded(async (e) => {
    e.stopPropagation();
    state[e.target.name] = e.target.value;
    // Another direction has other partners.
    if (e.target.name === "direction") state.partner = "";
    await reload();
  }));
  const heads = [el("h1", {}, "Situația comenzilor"), el("p", {}, `${app.firm.name} | ${roDate(span.from)} - ${roDate(span.to)}`)];
  const price = (r) => money(short(r.price, 2));
  const total = (list) => money(sum(list, (r) => r.value));
  const by = (key, label) => () => {
    const groups = [...new Set(rows.map((r) => r[key]))].map((name) => [name, rows.filter((r) => r[key] === name)]);
    printSheet(...heads, table([label, "Cantitate", "Valoare"], [...groups.map(([name, list]) => [name, short(list.reduce((s, r) => s + Number(r.quantity), 0).toFixed(3), 0), total(list)]), ["Total", "", total(rows)]]));
  };
  // What of a line's value is not invoiced yet.
  const waiting = (r) => (Number(r.quantity) ? ((Number(r.value) * (Number(r.quantity) - Number(r.invoiced))) / Number(r.quantity)).toFixed(2) : "0.00");
  // One row for each order, or for each line with its article; the sums of all at the end.
  const listed = (detailed) => () => {
    const shown = detailed ? rows.map((r) => [r, [r]]) : [...new Set(rows.map((r) => r.order))].map((id) => rows.filter((r) => r.order === id)).map((lines) => [lines[0], lines]);
    const extra = detailed ? ["Articol", "Cantitate", "Preț unitar"] : [];
    printSheet(...heads, table(["Data", "Nr. doc.", partner, "Data livrării", "Data închiderii", "Zile întârziere", ...extra, "Valoare", "Valoare nefacturată"], [
      ...shown.map(([r, lines]) => [roDate(r.date), r.number, r.partner, dateShown(r.delivery), dateShown(r.closed), r.days_late, ...(detailed ? [r.name, short(r.quantity), price(r)] : []), total(lines), money(sum(lines, waiting))]),
      ["Total general", "", "", "", "", "", ...extra.map(() => ""), total(rows), money(sum(rows, waiting))]]));
  };
  const consumptions = async () => {
    const lines = [];
    for (const id of new Set(rows.map((r) => r.order))) {
      const view = await book("GET", `/orders/${id}`);
      lines.push(...view.consumptions.map((c) => [view.number, c.name, c.unit, short(c.quantity)]));
    }
    printSheet(...heads, el("h2", {}, "Consumuri"), table(["Comanda", "Articol", "UM", "Cantitate"], lines));
  };
  const grid_ = grid([date("Data", "date"), text("Nr. doc.", "number"), text("Tip", "item_type"), text("Denumire articol", "name"), text("Cod", "code"), text("UM", "unit"), text("Gestiune", "warehouse"),
    { title: "Cantitate", num: true, show: (r) => short(r.quantity), sort: (r) => Number(r.quantity) }, { title: "Preț unitar", num: true, show: price, sort: (r) => Number(r.price) },
    amount("Valoare", (r) => r.value), { title: "Data livrării", show: (r) => dateShown(r.delivery) }, { title: "Data înch.", show: (r) => dateShown(r.closed) },
    { title: "Zile întârziere", num: true, show: (r) => r.days_late || "" }, { title: "Nr. factură", show: (r) => r.invoices }], rows);
  show(root, "Situație comenzi", bar,
    el("div", { class: "bar" }, button("Situație", listed(false)), button("Situație detaliată", listed(true)), button("Articole", by("name", "Articol")),
      button("Terți", by("partner", partner)), button("Consumuri", consumptions, { disabled: !out })),
    grid_, el("div", { class: "sums" }, boxes(["Valoare", total(rows)])));
}

export const commerce = {
  orderStatus,
  cheques,
  chequeReport,
  supplierStatement: (root) => statement(root, "in", "Situație furnizori"),
  customerStatement: (root) => statement(root, "out", "Situație clienți"),
  orders,
  contracts,
  deferrals,
};
