// The accounting screens.
import { kinds } from "./ui.js";
import { adjustmentTable } from "./closing-extra.js";
import { closingBar, closingMonth, taxPages } from "./tax.js";
import { deferralStep } from "./commerce.js";
import { enter } from "./start.js";
import { api } from "./auth.js";
import { dateBox } from "./dates.js";
import { reportOf } from "./saga.js";
import { closeAll } from "./windows.js";
import { updateChart } from "./chart.js";
import { rateOf } from "./online.js";
import { openSheet } from "./report.js";
import { docHead, page } from "./goods.js";
import { printSheet, table as sheetTable } from "./panel.js";
import { amount, app, ask, book, button, call, cents, check, choice, choose, digitsOnly, el, entryGrid, field, grid, guarded, idOrNull, iso, localTime, lookup, money, monthTitle, open, period, query, quickSearch, refresh, roDate, say, screens, send, short, show, text, today, typed, values, withHeaders, flag, newDate, newLine } from "./ui.js";

/** The turnover of the year so far, for the thresholds of the month closing. */
const turnoverNote = (t) => el("div", { class: "turnover" },
  el("h2", {}, "Plafoane"),
  el("p", { title: `Rulajul conturilor 70 de la începutul anului, la cursul din ${roDate(t.rate_date)}` }, `Cifra de afaceri: ${money(t.lei)} lei${t.euro ? ` (${money(t.euro)} EUR)` : ` (în euro nu se poate calcula: lipsește cursul din ${roDate(t.rate_date)}, din Cursuri valutare)`}.`),
  el("p", { title: "Bazele din jurnalul de vânzări de la începutul anului" }, `Cifra de afaceri pentru plafonul de TVA: ${money(t.vat)} lei`));

/** A month as it stands inside a sentence or a title: with a small letter. */
const monthIn = (month) => monthTitle(month).toLowerCase();

/** Numbers the steps of a month, whose order matters, and marks what each one is at. */
function numbered(steps) {
  [...steps.querySelectorAll(":scope > div:not(.month-end, .vat-adjustments) > span")].forEach((label, at) => {
    const state = label.querySelector("small").textContent;
    label.dataset.step = at + 1;
    label.dataset.state = state === "Validat" ? "done" : state === "De validat" ? "due" : "none";
  });
  return steps;
}

/** The steps of a month that is over: what was done and its entries. Nothing changes here. */
async function closedMonth(root, month) {
  const closed = await book("GET", `/closed-month${query({ month })}`);
  const note = el("div");
  show(root, `Închidere lună ${monthIn(month)}`, ...(await closingBar()),
    el("p", { class: "note" }, `Luna este închisă. Pentru a schimba ceva în ea, devalidați închiderile de după ea, din ${monthIn(app.closing.month)}.`),
    numbered(el("div", { class: "steps closing" }, ...closed.steps.map((s) => el("div", {},
      el("span", {}, s.label, el("br"), el("small", { class: "note" }, s.done ? "Validat" : "Nu a fost necesar în luna aceasta")),
      button("Validez", () => {}, { disabled: true }),
      button("N.C.", () => note.replaceChildren(el("h2", {}, `Nota contabilă: ${s.label}`), entryGrid(withHeaders(s.entries))), { disabled: !s.done, title: "Nota contabilă generată" }),
      button("Devalidez", () => {}, { disabled: true }))))),
    turnoverNote(closed.turnover), note);
}

export const books = {
  async firms(root) {
    const firms = await call("GET", "");
    // The classes to choose from; any four digits can still be typed.
    const caen = await (await send("/caen.tsv")).text();
    const caenList = el("datalist", { id: "caen-list" }, ...caen.split("\n").filter((l) => /^\d{4}\t/.test(l))
      .map((l) => { const [code, name] = l.split("\t"); return el("option", { value: code }, name); }));
    let selected = app.firm;
    const holder = el("div");
    const edit = (firm) => {
      const isNew = !firm.code;
      const form = el("form", { class: "form" },
        field("Denumirea societății", "name", firm.name, { required: true, maxlength: "100" }),
        field("Cod fiscal", "tax_code", firm.tax_code, { inputmode: "numeric", required: true, oninput: digitsOnly }),
        field("Nr. registrul comerțului", "trade_register", firm.trade_register),
        field("Cod CAEN", "caen", firm.caen, { list: "caen-list", maxlength: 4 }),
        caenList,
        field("Capital social", "share_capital", firm.share_capital),
        newLine(), field("Județ", "county", firm.county), field("Localitate", "city", firm.city),
        ...[["street", "Strada"], ["number", "Nr."], ["block", "Bl."], ["staircase", "Sc."], ["floor", "Et."], ["apartment", "Ap."]].map(([key, label]) => field(label, key, firm[key], { maxlength: 100 })),
        field("Adresa întreagă", "address", firm.address, { title: "Se scrie singură din stradă, nr., bl., sc., et. și ap. O completați numai când acelea sunt goale." }),
        ...[1, 2].flatMap((n) => [newLine(), field(`Cont ${n} (IBAN)`, `iban_${n}`, firm[`iban_${n}`]), field("Banca", `bank_${n}`, firm[`bank_${n}`]), field("Filiala", `branch_${n}`, firm[`branch_${n}`])]),
        newLine(), check("Blocat", "blocked", firm.blocked),
        el("div", { class: "bar" },
          button("_Salvez", async () => {
            const data = { ...values(form), code: firm.code ?? "" };
            const saved = isNew ? await call("POST", "", data) : (await call("PUT", "", data), data);
            if (data.blocked) {
              if (app.firm?.code === saved.code) app.firm = app.start = app.closing = null;
              say(`Societatea ${saved.code} a fost salvată și blocată`);
              return open("firms");
            }
            await choose(saved);
            say(`Societatea ${saved.code} a fost salvată`);
            await open(isNew ? "opening" : "firms");
          }, { class: "main" }),
          button("_Renunț", () => holder.replaceChildren())));
      // With the parts filled, the address is written from them.
      const parts = ["street", "number", "block", "staircase", "floor", "apartment"].map((key) => form.querySelector(`[name=${key}]`));
      const single = () => { form.querySelector("[name=address]").readOnly = parts.some((p) => p.value.trim()); };
      for (const part of parts) part.addEventListener("input", single);
      single();
      holder.replaceChildren(form);
      form.querySelector("input").focus();
    };
    const table = grid([text("Cod", "code"), text("Denumirea societății", "name"), text("Cod fiscal", "tax_code"), text("Nr. reg. com.", "trade_register"), flag("Blocat", "blocked")],
      firms, { remember: (f) => { selected = f; } });
    /** Works with the selected company and opens one of the pages that take figures over. */
    const takeover = (screen) => async () => {
      if (!selected) return say("Selectați o societate", true);
      if (selected.blocked) return say("Societatea este blocată. Deblocați-o întâi", true);
      closeAll();
      await enter(selected);
      await open(screen);
    };
    /** What the takeover said stays with the company. */
    const report = async () => {
      if (!selected?.origin) return say("Selectați o societate preluată din SAGA C", true);
      holder.replaceChildren(reportOf(await api("GET", `/api/saga/reports/${selected.code}`)));
    };
    // The same deletion as in "Întreținere BD": the program asks, saves and moves the folder aside.
    const remove = async () => {
      if (!selected) return say("Selectați o societate", true);
      await api("POST", `/api/maintenance/${selected.code}/delete`, {});
      if (app.firm?.code === selected.code) app.firm = app.closing = app.start = null;
      say(`Societatea ${selected.code} a fost ștearsă`);
      location.reload();
    };
    show(root, "Configurare societăți",
      el("div", { class: "bar" },
        button("_Adaug", () => edit({})),
        button("_Modific", () => (selected ? edit(selected) : say("Selectați o societate", true))),
        button("_Șterg", remove, { disabled: !app.user.admin }),
        button("Preluare date contabile...", takeover("opening")),
        button("Preluare stocuri inițiale...", takeover("openingStock")),
        ...(app.user.admin && firms.some((f) => f.origin) ? [button("Raportul preluării din SAGA C", report)] : []),
        button("_Lucrez cu societatea selectată", async () => {
          if (!selected) return say("Selectați o societate", true);
          if (selected.blocked) return say("Societatea este blocată. Deblocați-o întâi", true);
          closeAll();
          await enter(selected);
        }, { class: "main" }),
        quickSearch(() => table)),
      holder, table);
  },

  async settings(root) {
    const s = app.settings;
    // These two are changed in "Informații generale", which saves the same settings: here they are only shown.
    const elsewhere = (label, names, key) => el("label", {}, label, el("output", { class: "elsewhere", "data-setting": key }, names[s[key]]),
      el("small", { class: "note" }, "se schimbă în „Informații generale”"));
    const form = el("form", { class: "form" },
      choice("Închiderea cheltuielilor și veniturilor", "result_closing", [["monthly", "Lunar"], ["quarterly", "Trimestrial"]], s.result_closing),
      elsewhere("Perioada fiscală TVA", { monthly: "Lunar", quarterly: "Trimestrial", none: "Neplătitor" }, "vat"),
      field("Contul de închidere a cheltuielilor și veniturilor", "result_account", s.result_account, { list: "account-list" }),
      el("label", { class: "treasury" }, "Conturi de casă, bancă și deconturi",
        el("input", { name: "treasury", value: s.treasury.join(" "), autocomplete: "off", "aria-label": "Conturi de casă, bancă și deconturi", "aria-describedby": "treasury-rule" }),
        el("small", { class: "note", id: "treasury-rule" }, "conturi separate prin spațiu")),
      elsewhere("Metoda de descărcare din stoc", { fifo: "FIFO", lifo: "LIFO", average: "Cost mediu ponderat", manual: "Manuală", intermittent: "Inventar intermitent" }, "stock_method"),
      check("Formula cu rulaje cumulate pentru gestiunile global-valorice", "cumulated_markup", s.cumulated_markup),
      el("div", { class: "bar" }, button("_Salvez setările contabile", async () => {
        // What is only shown has no name, so it keeps what is saved now.
        const read = values(form);
        await book("PUT", "/settings", { ...app.settings, ...read, treasury: read.treasury.split(/\s+/).filter(Boolean) });
        await refresh();
        say("Setările au fost salvate");
      }, { class: "main" })));
    show(root, "Setări diverse", el("h2", {}, "Setări contabile"), form);
  },

  async accounts(root) {
    // What is typed for an account is written with capitals, as in the reference program.
    const capitals = (e) => {
      const { selectionStart, selectionEnd } = e.target;
      e.target.value = e.target.value.toLocaleUpperCase("ro");
      e.target.setSelectionRange(selectionStart, selectionEnd);
    };
    let selected = null;
    const holder = el("div");
    const resultAnalytics = app.accounts.filter((a) => /^121[.0-9]/.test(a.symbol));
    const edit = (account, isNew) => {
      // What an analytic account is, and of which one the typed symbol would be.
      const kin = isNew ? el("p", { class: "note" }) : null;
      const tell = (symbol) => {
        const parent = symbol.includes(".") && app.accounts.find((a) => a.symbol === symbol.replace(/\.[^.]*$/, ""));
        if (kin) kin.textContent = `Cont analitic: cont sintetic, punct, cod (ex. 4111.001).${parent ? ` Acum: analitic al contului ${parent.symbol} ${parent.name}.` : ""}`;
      };
      tell(account.symbol);
      const form = el("form", { class: "form" },
        field("Cont", "symbol", account.symbol, { maxlength: "20", oninput: (e) => { capitals(e); tell(e.target.value.trim()); }, onchange: (e) => {
          const parent = app.accounts.find((a) => a.symbol === e.target.value.trim().replace(/\.[^.]*$/, ""));
          if (isNew && parent) form.querySelector("[name=function]").value = parent.function;
        } }),
        field("Denumire", "name", account.name, { maxlength: "100", oninput: capitals }),
        // The list shows the letter; the choice says what it stands for.
        choice("Tip", "function", [["A", "A - Activ"], ["P", "P - Pasiv"], ["B", "B - Bifuncțional"]], account.function),
        resultAnalytics.length ? choice("Cont închidere c/v", "closing_account", [["", ""], ...app.accounts.filter((a) => a.symbol === "121" || resultAnalytics.includes(a)).map((a) => [a.symbol, `${a.symbol} ${a.name}`])], account.closing_account ?? "") : null,
        check("Blocat", "blocked", account.blocked),
        kin,
        el("div", { class: "bar" },
          button("_Salvez", async () => {
            const read = values(form);
            await book(isNew ? "POST" : "PUT", "/accounts", { ...read, closing_account: read.closing_account || null, ...(isNew ? {} : { was: account.symbol }) });
            await refresh();
            say(`Contul ${read.symbol} a fost salvat`);
            await open("accounts");
          }, { class: "main" }),
          button("_Renunț", () => holder.replaceChildren())));
      holder.replaceChildren(form);
      form.querySelector(isNew ? "[name=symbol]" : "[name=name]").focus();
    };
    const table = grid([text("Cont", "symbol"), text("Denumire", "name"), text("Tip", "function"),
      ...(resultAnalytics.length ? [text("Cont închidere c/v", "closing_account")] : []),
      flag("Blocat", "blocked")], app.accounts, { remember: (a) => { selected = a; } });
    show(root, "Plan conturi",
      el("div", { class: "bar" },
        button("_Adaug", () => edit({ symbol: selected ? `${selected.symbol}.` : "", name: "", function: selected?.function ?? "A" }, true)),
        button("_Modific", () => (selected ? edit(selected, false) : say("Selectați un cont", true))),
        button("_Șterg", async () => {
          if (!selected) return say("Selectați un cont", true);
          if (!(await ask(`Ștergeți contul ${selected.symbol} ${selected.name}?`))) return;
          await book("DELETE", `/accounts/${encodeURIComponent(selected.symbol)}`);
          await refresh();
          await open("accounts");
        }),
        button("Act_ualizare", updateChart, { title: "După schimbarea tipului de contabilitate" }),
        quickSearch(() => table)),
      holder, table);
  },

  async opening(root) {
    // A currency takes over the same columns, in its own sums.
    const currency = app.openingCurrency ?? "RON";
    const foreign = currency !== "RON";
    const path = foreign ? `/opening-currency${query({ currency })}` : "/opening";
    const lines = new Map((await book("GET", path)).map((l) => [l.account, l]));
    const currencies = await book("GET", "/opening-currencies");
    const none = { debit: "0.00", credit: "0.00" };
    if (app.start) app.openingMonth = app.start;
    const rows = app.accounts.map((a) => ({ ...a, initial: none, prior: none, ...(lines.get(a.symbol) ?? {}) }));
    const filled = [...lines.values()].filter((l) => !/^[89]/.test(l.account));
    const sum = (part, side) => (filled.reduce((s, l) => s + cents(l[part][side]), 0) / 100).toFixed(2);
    const locked = Boolean(app.start);
    const january = () => app.openingMonth.endsWith("-01");
    const balances = new Map(app.accounts.map((a) => {
      const line = lines.get(a.symbol)?.prior ?? none;
      const net = cents(line.debit) - cents(line.credit);
      const onDebit = a.function === "A" || (a.function === "B" && net > 0);
      const text = ((onDebit ? net : -net) / 100).toFixed(2);
      return [a.symbol, onDebit ? { debit: text, credit: "0.00" } : { debit: "0.00", credit: text }];
    }));
    let selected = null;
    const holder = el("div");
    const edit = (row) => {
      const form = el("form", { class: "form" },
        field("Cont", "account", row.symbol, { readonly: true }), field("Denumire", "label", row.name, { readonly: true }),
        field("Debit inițial an", "di", row.initial.debit), field("Credit inițial an", "ci", row.initial.credit),
        field("Debit precedent", "dp", row.prior.debit, { readonly: january() }), field("Credit precedent", "cp", row.prior.credit, { readonly: january() }),
        el("div", { class: "bar" },
          button("_Salvez", async () => {
            const v = values(form);
            const initial = { debit: typed(v.di), credit: typed(v.ci) };
            const line = { account: v.account, initial, prior: january() ? initial : { debit: typed(v.dp), credit: typed(v.cp) } };
            await book("PUT", foreign ? "/opening-currency" : "/opening", foreign ? { ...line, currency } : line);
            await open("opening");
          }, { class: "main" }),
          button("_Renunț", () => holder.replaceChildren())));
      holder.replaceChildren(form);
      form.querySelector("[name=di]").select();
    };
    const total = {};
    const column = (title, part, side) => amount(title, (r) => r[part][side], () => sum(part, side));
    const table = grid([text("Cont", "symbol"), text("Denumire", "name"),
      column("Debit inițial an", "initial", "debit"), column("Credit inițial an", "initial", "credit"),
      column("Debit precedent", "prior", "debit"), column("Credit precedent", "prior", "credit"),
      ...[["Sold debitor", "debit"], ["Sold creditor", "credit"]].map(([title, side]) => amount(title, (r) => balances.get(r.symbol)[side],
        () => (filled.reduce((s, l) => s + cents(balances.get(l.account)[side]), 0) / 100).toFixed(2)))],
      rows, { remember: (r) => { selected = r; }, total });
    const month = el("input", { type: "month", name: "month", value: app.openingMonth, disabled: locked, onchange: guarded(async (e) => {
      app.openingMonth = e.target.value || app.openingMonth;
      await open("opening");
    }) });
    const startMonth = el("label", {}, "Luna de începere", month);
    dateBox(month);
    const money_ = choice("Moneda", "opening_currency", ["RON", ...currencies].map((c) => [c, c]), currency);
    money_.addEventListener("change", guarded(async (e) => {
      app.openingCurrency = e.target.value;
      await open("opening");
    }));
    show(root, "Preluare date contabile",
      el("div", { class: "bar" },
        startMonth,
        money_,
        button("_Modific", () => (selected ? edit(selected) : say("Selectați un cont", true)), { disabled: locked }),
        button("_Validare", async () => {
          await book("POST", "/opening/validation", { month: app.openingMonth });
          await choose(app.firm);
          say("Preluarea a fost validată. Meniurile sunt active");
          await open("entries");
        }, { disabled: locked, class: "main" }),
        button("_Devalidare", async () => {
          await book("DELETE", "/opening/validation");
          await refresh();
          await open("opening");
        }, { disabled: !locked }),
        button("N.C. sold inițial an", async () => holder.replaceChildren(el("h2", {}, "Nota contabilă"), entryGrid(await book("GET", "/opening/entries"))), { disabled: !locked }),
        // Only a start after January has sums of earlier months.
        ...(january() ? [] : [button("N.C. rulaje preluate", async () => holder.replaceChildren(el("h2", {}, "Nota contabilă"), entryGrid(await book("GET", "/opening/turnover-entries"))), { disabled: !locked })]),
        quickSearch(() => table)),
      el("p", { class: "note" }, locked ? "Soldurile inițiale sunt validate. Apăsați Devalidare pentru a le modifica."
        : "Soldurile inițiale nu sunt validate. Completați-le, apoi apăsați Validare: meniul se activează după validare."),
      foreign ? el("p", { class: "note" }, `Sume în ${currency}, fără curs. Sumele în lei rămân în coloanele pentru RON.`) : null,
      holder, table);
    // The other background says that these are not sums in lei.
    root.classList.toggle("foreign", foreign);
  },

  async entries(root) {
    const rows = await book("GET", `/entries${query({ from: app.from, to: app.to })}`);
    const inCurrency = await book("GET", `/entry-currencies${query({ from: app.from, to: app.to })}`);
    // Which entries the program made, and which of them were changed by hand.
    const marks = await book("GET", `/entry-marks${query({ from: app.from, to: app.to })}`);
    const generated = new Set(marks.generated);
    const edited = new Set(marks.edited);
    // The entry that a jump from elsewhere names, only for this first drawing.
    const jumped = app.entry;
    delete app.entry;
    let selected = null;
    const holder = el("div");
    const editor = (entry) => {
      const isNew = !entry.id;
      const nameOf = (symbol) => app.accounts.find((a) => a.symbol === symbol)?.name ?? "";
      /** Fills the explanation with an account name until the user writes his own. */
      const explain = (input, name) => {
        if (name && (!input.value || input.value === input.dataset.auto)) input.value = input.dataset.auto = name;
      };
      const explainEntry = () => {
        const v = values(form);
        explain(form.querySelector("[name=explanation]"), nameOf(v.debit === "%" ? v.credit : v.debit));
      };
      const lines = el("div", { class: "bar" });
      const form = el("form", { class: "form" });
      const addLine = () => {
        const v = values(form);
        if ((v.debit === "%") === (v.credit === "%")) return say("Completați semnul % la unul dintre conturi", true);
        const line = el("div", { class: "bar compound" },
          el("label", {}, v.debit === "%" ? "Cont debit" : "Cont credit", el("input", { "data-line": "account", list: "account-list", required: true, onchange: (e) => explain(line.querySelector("[data-line=explanation]"), nameOf(e.target.value.trim())) })),
          el("label", {}, "Suma", el("input", { "data-line": "amount", inputmode: "decimal", required: true })),
          el("label", {}, "Explicație", el("input", { "data-line": "explanation" })),
          button("Elimin linia", () => line.remove()));
        lines.append(line);
        line.querySelector("input").focus();
      };
      const readLines = () => [...lines.querySelectorAll(".compound")].map((l) => Object.fromEntries([...l.querySelectorAll("[data-line]")].map((i) => [i.dataset.line, i.value.trim()])));
      // The sum in lei follows the amount and the rate; the user can still type over it.
      // Without a rate, the sum in lei and the amount give it, as in the reference program.
      const inLei = () => {
        const v = values(form);
        const rate = Number(v.rate.replace(",", "."));
        const [lei, foreign] = [Number(typed(v.amount)), Number(typed(v.in_currency))];
        if (!rate && lei && foreign) form.querySelector("[name=rate]").value = short((lei / foreign).toFixed(4), 2);
        if (rate && v.in_currency) form.querySelector("[name=amount]").value = (Math.round(Number(typed(v.in_currency)) * rate * 100) / 100).toFixed(2);
      };
      /** The stored rate of the day of the entry, when the field is empty. */
      const proposeRate = guarded(async () => {
        const v = values(form);
        if (v.currency.length !== 3 || !v.date || v.rate) return;
        const stored = await rateOf(v.currency.toUpperCase(), v.date);
        if (stored && !form.querySelector("[name=rate]").value) {
          form.querySelector("[name=rate]").value = short(stored.rate, 4);
          inLei();
        }
      });
      const equalise = () => {
        const sum = readLines().reduce((s, l) => s + cents(typed(l.amount)), 0);
        form.querySelector("[name=amount]").value = (sum / 100).toFixed(2);
      };
      form.append(
        field("Data", "date", entry.date, { type: "date", required: true }),
        field("Nr. document", "document", entry.document, { maxlength: "18" }),
        field("Cont debit", "debit", entry.debit, { list: "account-list", onchange: explainEntry }),
        field("Cont credit", "credit", entry.credit, { list: "account-list", onchange: explainEntry }),
        field("Suma", "amount", entry.amount ?? "", { inputmode: "decimal" }),
        field("Explicație", "explanation", entry.explanation),
        // The kinds that the books have are offered too: an import can bring its own.
        choice("Tip", "kind", [...new Set([...kinds, ...rows.map((r) => r.kind), entry.kind])].map((k) => [k, k]), entry.kind),
        // Under their columns, with the words of those.
        field("Valuta", "currency", inCurrency[entry.id]?.currency ?? "", { maxlength: "3", title: "Valuta, numai la o operație în valută", onchange: () => proposeRate() }),
        field("Curs", "rate", inCurrency[entry.id] ? short(inCurrency[entry.id].rate, 4) : "", { inputmode: "decimal", onchange: () => inLei() }),
        field("Suma - valuta", "in_currency", inCurrency[entry.id]?.amount ?? "", { inputmode: "decimal", onchange: () => inLei() }),
        lines,
        el("div", { class: "bar" },
          button("_Salvez", async () => {
            const v = values(form);
            // As in the reference program, an account with analytics takes no typed entry of its own; what
            // an entry has already stays.
            const typedAccounts = [v.debit === entry.debit ? "" : v.debit, v.credit === entry.credit ? "" : v.credit, ...readLines().map((l) => l.account)];
            const parent = typedAccounts.find((x) => x && x !== "%" && app.accounts.some((a) => a.symbol.startsWith(`${x}.`)));
            if (parent) return say(`Contul ${parent} are analitice. Alegeți un analitic al lui`, true);
            if (v.debit === "%" || v.credit === "%") {
              const side = v.debit === "%" ? "C" : "D";
              await book("POST", "/compounds", {
                date: v.date, document: v.document, side, account: side === "D" ? v.debit : v.credit,
                total: typed(v.amount), explanation: v.explanation, kind: v.kind,
                lines: readLines().map((l) => ({ ...l, amount: typed(l.amount) })),
              });
            } else {
              const made = await book(isNew ? "POST" : "PUT", isNew ? "/entries" : `/entries/${entry.id}`, { date: v.date, document: v.document, debit: v.debit, credit: v.credit, amount: typed(v.amount), explanation: v.explanation, kind: v.kind });
              // The currency of a generated entry stays that of its document.
              if (v.in_currency && !generated.has(entry.id)) await book("POST", `/entries/${isNew ? made : entry.id}/currency`, { currency: v.currency.toUpperCase(), rate: typed(v.rate), amount: typed(v.in_currency) });
            }
            await refresh();
            say(v.date < app.from || v.date > app.to ? "Articolul a fost salvat, dar data lui nu este în intervalul afișat" : "Articolul a fost salvat");
            await open("entries");
          }, { class: "main" }),
          button("Linie _nouă (Ctrl+Enter)", addLine, { disabled: !isNew }),
          button("_Renunț", () => holder.replaceChildren())));
      // Only the total of a compound entry must be there: it is checked against its lines.
      form.addEventListener("input", () => {
        const v = values(form);
        form.querySelector("[name=amount]").required = v.debit === "%" || v.credit === "%";
      });
      balance = isNew ? equalise : null;
      form.addEventListener("keydown", (e) => { if (isNew && e.ctrlKey && e.key === "Enter") { e.preventDefault(); addLine(); } });
      holder.replaceChildren(form);
      const first = isNew ? form.querySelector(".date") ?? form.querySelector("[name=date]") : form.querySelector("[name=document]");
      first.focus();
      if (isNew) first.select();
    };
    let balance = null;
    const cardOf = async (side) => {
      const account = selected && (selected[side] || (selected.compound !== null && rows.find((e) => e.id === selected.id)?.[side]));
      if (!account || account === "%") return say("Selectați un articol", true);
      await openSheet(account, selected.date);
    };
    const activities = await book("GET", "/groups/activities");
    const chosen = activities.length ? await book("GET", `/entry-activities${query({ from: app.from, to: app.to })}`) : [];
    const activityForm = () => {
      if (!selected?.id) return say("Selectați un articol", true);
      const pick = lookup("Activitate (gol: după document)", "activity", activities, chosen.find(([entry]) => entry === selected.id)?.[1]);
      holder.replaceChildren(el("div", { class: "bar" }, pick, button("Salvez activitatea", async () => {
        await book("PUT", `/entries/${selected.id}/activity`, { activity: idOrNull(pick.querySelector("select").value) });
        await open("entries");
        say("Activitatea a fost salvată");
      })));
    };
    const currencyOf = (e) => (e.header ? null : inCurrency[e.id]);
    const shownRows = withHeaders(rows);
    selected = shownRows.find((e) => !e.header && e.id === jumped) ?? null;
    const table = entryGrid(shownRows, { selected: (e) => e === selected, remember: (e) => { selected = e; }, last: true, group: (e) => e.compound }, [
      { title: "Valuta", show: (e) => currencyOf(e)?.currency ?? "" },
      { title: "Curs", num: true, show: (e) => (currencyOf(e) ? short(currencyOf(e).rate, 4) : "") },
      { title: "Suma - valuta", num: true, show: (e) => (currencyOf(e) ? money(currencyOf(e).amount) : "") },
      ...(edited.size ? [{ title: "Modificat", show: (e) => (!e.header && edited.has(e.id) ? "de mână" : "") }] : []),
    ]);
    show(root, "Articole contabile",
      period(() => open("entries"),
        button("_Adaug", () => editor({ date: newDate(), document: "", debit: "", credit: "", explanation: "", kind: "Diverse" })),
        button("_Modific", () => {
          if (!selected) return say("Selectați un articol", true);
          // A line of a generated compound entry can change in place.
          if (selected.compound !== null && (selected.header || !generated.has(selected.id))) return say("Articolul compus se șterge și se adaugă din nou", true);
          editor(rows.find((e) => e.id === selected.id));
        }),
        button("_Șterg", async () => {
          if (!selected) return say("Selectați un articol", true);
          const what = selected.compound === null ? "articolul selectat" : "tot articolul compus";
          if (!(await ask(`Ștergeți ${what}? Datele se pierd definitiv.`))) return;
          await book("DELETE", `/entries/${selected.id}`);
          await refresh();
          await open("entries");
        }),
        ...(activities.length ? [button("Activitate", activityForm)] : []),
        button("_Egalizare", () => (balance && holder.querySelector(".compound") ? balance() : say("Adăugați întâi un articol compus: semnul % la un cont, apoi Ctrl+Enter", true)))),
      el("div", { class: "bar" }, button("Fișă debit", () => cardOf("debit")), button("Fișă credit", () => cardOf("credit")), button("Tipări_re...", () => print()), quickSearch(() => table)),
      el("span", { class: "hint narrow" }, "<Ctrl>+<Enter> pentru adăugare linie în articole contabile compuse"),
      holder, table);
    if (selected) table.model.sight();
  },

  async closing(root) {
    const c = app.closing;
    const month = closingMonth();
    const quarterEnd = Number(month.slice(5)) % 3 === 0;
    // The pages of December stay shut in another month.
    if (["d101", "d392"].includes(app.closingTab) && !month.endsWith("-12")) app.closingTab = "close";
    if (app.closingTab === "d101" && (await book("GET", `/tax/regime${query({ month })}`)) !== "profit") app.closingTab = "close";
    if (app.closingTab === "tax" && !quarterEnd) app.closingTab = "close";
    if ((quarterEnd || app.closingTab === "d100") && (app.closingTab ?? "close") !== "close") {
      const content = el("div");
      const actions = await taxPages(content);
      return show(root, `Închidere lună ${monthIn(month)}`, ...(await closingBar()), content, actions);
    }
    if (month !== c.month) return closedMonth(root, month);
    const note = el("div");
    const reload = async () => { await choose(app.firm); await open("closing"); };
    const step = (label, name, done, due, body, ...more) => el("div", { "data-closes": name },
      el("span", {}, label, el("br"), el("small", { class: "note" }, done ? "Validat" : due ? "De validat" : "Nu este necesar luna aceasta")),
      button("Validez", async () => { await book("POST", `/closing/${name}`, await body()); await reload(); }, { disabled: done || !due }),
      button("N.C.", async () => {
        const rows = await book("GET", `/closing/${name}`);
        note.replaceChildren(el("h2", {}, "Nota contabilă"), entryGrid(withHeaders(rows)),
          el("div", { class: "bar" }, button("Tipărire...", () => printSheet(el("h1", {}, `Notă contabilă: ${label}`), el("p", {}, `${app.firm.name} | ${monthTitle(c.month)}`), entryGrid(withHeaders(rows))))));
      }, { disabled: !done, title: "Nota contabilă generată" }),
      button("Devalidez", async () => { await book("DELETE", `/closing/${name}`); await reload(); }, { disabled: !done }),
      ...more);
    const ready = ["stock", "discharge", "vat", "result"].every((name) => c[`${name}_done`] || !c[`${name}_due`]);
    // Outside VAT there is nothing to close: the step shows as done, with no button to press.
    const outside = app.settings.vat === "none" && !c.vat_done;
    const done = (label) => el("div", {},
      el("span", {}, label, el("br"), el("small", { class: "note" }, "Validat")),
      ...["Validez", "N.C.", "Devalidez"].map((name) => button(name, () => {}, { disabled: true })));
    const coefficient = button("Calcul K", async () => {
      const shops = await book("GET", "/closing/discharge/calculation");
      const sum = (title, key) => amount(title, (r) => r[key]);
      note.replaceChildren(el("h2", {}, "Calculul coeficientului K"), grid([text("Gestiuni", "warehouses"),
        sum("Sold inițial 378", "initial_378"), sum("Rulaj creditor 378", "credit_378"), sum("Sold inițial 371", "initial_371"),
        sum("Rulaj debitor 371", "debit_371"), sum("Sold inițial 4428", "initial_4428"), sum("Rulaj creditor 4428", "credit_4428"),
        { title: "K", num: true, show: (r) => r.coefficient }, sum("Vânzări (707)", "sales"), sum("Adaos (378)", "markup"),
        sum("TVA (4428)", "vat"), sum("Cost (607)", "cost")], shops),
      button("Tipărire calcul", () => coefficientSheet(shops, c.month)));
    });
    const adjustments = !outside && !c.vat_done ? await book("GET", "/vat-adjustments") : [];
    const steps = numbered(el("div", { class: "steps closing" },
        ...(c.stock_due || c.stock_done ? [step("Înregistrare operații contabile aferente stocurilor", "stock", c.stock_done, c.stock_due, () => ({}))] : []),
        ...(c.discharge_due || c.discharge_done ? [step("Descărcare mărfuri vândute (global-valoric)", "discharge", c.discharge_done, c.discharge_due, () => ({}), coefficient)] : []),
        outside ? done("Închidere TVA") : step("Închidere TVA", "vat", c.vat_done, c.vat_due, async () => ({
          offset: cents(c.vat_offset) > 0 && (await ask(`Compensați TVA de plată cu TVA de recuperat? Articolul 4423 = 4424, suma ${money(c.vat_offset)}.`, true)) === true,
          adjust: adjustments.length > 0 && (await ask("Înregistrați și reglarea conturilor de TVA neexigibilă din tabelul de mai jos?")) === true,
        })),
        ...(adjustments.length ? [el("div", { class: "vat-adjustments" }, el("p", { class: "note" }, "4428 diferă de TVA din facturile neîncasate sau neplătite:"), adjustmentTable(adjustments))] : []),
        await deferralStep(note, reload),
        // The step stays open to a month with nothing to book, so it can always be validated.
        step("Înregistrare amortizare imobilizări", "depreciation", c.depreciation_done, true, () => ({})),
        step("Închidere conturi de cheltuieli și venituri", "result", c.result_done, c.result_due, () => ({}))));
    // Why the two buttons that end a month are off, beside them.
    const waiting = ["stock", "discharge", "vat", "result"].filter((name) => c[`${name}_due`] && !c[`${name}_done`])
      .map((name) => steps.querySelector(`[data-closes="${name}"] > span`)?.dataset.step).filter(Boolean);
    const after = waiting.length > 1 ? `pașilor ${waiting.slice(0, -1).join(", ")} și ${waiting.at(-1)}` : `pasului ${waiting[0]}`;
    const inWork = c.stock_done || c.discharge_done || c.vat_done || c.depreciation_done || c.tax_done || c.result_done;
    const reopens = !c.last_closed ? "Nu există o lună închisă de redeschis."
      : inWork ? `Pentru a redeschide ${monthIn(c.last_closed)}, devalidați întâi ce este validat în ${monthIn(c.month)}${c.tax_done ? ", și impozitul" : ""}.`
        : `Redeschide ${monthIn(c.last_closed)}.`;
    steps.append(el("div", { class: "month-end" },
      el("span", {}, button("Validare închidere _lună", async () => {
        await book("POST", "/closing/month", {});
        await reload();
        say("Luna a fost închisă");
      }, { class: "main", disabled: !ready }), ready ? null : el("small", { class: "note" }, `Se activează după validarea ${after}.`)),
      el("span", {}, button(c.last_closed ? `_Devalidare închidere lună: ${monthIn(c.last_closed)}` : "_Devalidare închidere lună", async () => {
        await book("DELETE", "/closing/month");
        await reload();
      }, { disabled: !c.last_closed || inWork }), el("small", { class: "note" }, reopens))));
    show(root, `Închidere lună ${monthIn(c.month)}`,
      ...(await closingBar()),
      steps,
      turnoverNote(await book("GET", "/closing-turnover")),
      note);
  },

  async inventory(root, options = {}) {
    const year = options.year ?? app.from.slice(0, 4);
    const rows = await book("GET", `/inventory${query({ year })}`);
    let selected = null;
    const holder = el("div");
    const edit = (row) => {
      const form = el("form", { class: "form" },
        field("Cont", "account", row.account, { readonly: true }), field("Valoare contabilă", "book", row.book, { readonly: true }),
        field("Valoare de inventar", "counted", row.counted, { inputmode: "decimal" }), field("Cauze diferențe", "reason", row.reason),
        el("div", { class: "bar" },
          button("_Salvez", async () => {
            const v = values(form);
            await book("PUT", "/inventory", { year: Number(year), account: v.account, counted: typed(v.counted), reason: v.reason });
            await screens.inventory(root, { year });
          }, { class: "main" }),
          button("_Renunț", () => holder.replaceChildren())));
      holder.replaceChildren(form);
      form.querySelector("[name=counted]").select();
    };
    const table = grid([text("Cont", "account"), text("Elemente inventariate", "name"), amount("Valoare contabilă", (r) => r.book),
      amount("Valoare de inventar", (r) => r.counted), amount("Diferențe", (r) => r.difference), text("Cauze diferențe", "reason")],
      rows, { remember: (r) => { selected = r; } });
    // The values are the balances at the end of the year that is chosen.
    const end = `${year}-12-31`;
    show(root, `Registru inventar la ${roDate(end)}`,
      iso(today) < end ? el("p", { class: "note" }, `Anul ${year} nu s-a încheiat: soldurile cuprind articolele înregistrate până acum.`) : null,
      el("div", { class: "bar" },
        field("An", "year", year, { type: "number", min: 1900, max: 9999, onchange: guarded((e) => screens.inventory(root, { year: e.target.value })) }),
        button("_Modific", () => (selected ? edit(selected) : say("Selectați un cont", true))),
        button("_Tipărire", () => print()), quickSearch(() => table)),
      holder, table);
    // A crossed circle does not say what it hides: this button keeps its words.
    const zero = [...root.querySelectorAll(".strip .tool")].find((node) => node.textContent === "Solduri zero");
    if (!zero) return;
    Object.assign(zero.querySelector(".sr"), { className: "", textContent: "Ascund soldurile zero" });
    zero.setAttribute("aria-pressed", "false");
    zero.addEventListener("click", () => zero.setAttribute("aria-pressed", String(table.model.filtered())));
  },

  async log(root) {
    const rows = await book("GET", "/log");
    show(root, "Jurnal operare", grid([{ title: "Data și ora", show: (r) => localTime(r.at) }, text("Utilizator", "user"), text("Operația", "action"), text("Detalii", "detail")], rows));
  },
};

/** The computation of the K coefficient on paper: for each warehouse its turnover, the formula
 * with its numbers, what is taken out and what stays on 371. */
function coefficientSheet(shops, month) {
  const value = (amount) => money(Number(amount).toFixed(2));
  if (!shops.length) return say("Nicio gestiune global-valorică", true);
  printSheet(page(...docHead("Calcul descărcare gestiune global-valorică", "", "", [`Perioada ${roDate(shops[0].since)} - ${roDate(iso(new Date(Number(month.slice(0, 4)), Number(month.slice(5)), 0)))}`]),
    ...shops.flatMap((r) => [el("h2", {}, r.warehouses),
        sheetTable(["Cont", "Sold inițial", "Rulaj"], [["371", value(r.initial_371), value(r.debit_371)], ["378", value(r.initial_378), value(r.credit_378)], ["4428", value(r.initial_4428), value(r.credit_4428)]]),
        el("p", {}, `K = (${value(r.initial_378)} + ${value(r.credit_378)}) / (${value(r.initial_371)} + ${value(r.debit_371)} - ${value(r.initial_4428)} - ${value(r.credit_4428)}) = ${r.coefficient}`),
        el("p", {}, `Vânzări (707): ${value(r.sales)} | Adaos descărcat (378): ${value(r.markup)} | TVA (4428): ${value(r.vat)} | Cost (607): ${value(r.cost)}`),
        el("p", {}, `Sold final 371: ${value(r.left_371)}`)])));
}
