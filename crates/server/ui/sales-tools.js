// Tools of the sales, purchase, cash and bank screens: statement import, cash documents,
// quick search and adding of partners and articles, line import and storno links.
import { api } from "./auth.js";
import { panel as window_ } from "./common.js";
import { fileField } from "./file-field.js";
import { courierBar, fillFromRegister, recordCheck } from "./online.js";
import { formatChoice } from "./people.js";
import { expenseDialog } from "./expense-report.js";
import { panel, printSheet, small, table, tickBox } from "./panel.js";
import { download } from "./tax.js";
import { cashCount, dispositionSheet, loanSheet, payee, paymentOrderSheet, preprintedReceipt, receiptPlaces, receiptSheet, registerSheet, settlesText, transferSheet } from "./sales-print.js";
import { app, ask, book, button, cents, check, choice, el, field, guarded, idOrNull, lookup, money, open, query, roDate, say, typed, values } from "./ui.js";
import { settlePanel } from "./treasury.js";

const url = (path, parameters) => `/api/companies/${app.firm.code}${path}${query(parameters)}`;
const filePicker = (label, accept, onchange) => fileField(el("input", { type: "file", accept, "aria-label": label, onchange: guarded(async (event) => {
  const [picked] = event.target.files;
  if (!picked) return;
  if (picked.size > 5 * 1024 * 1024) return say("Fișierul depășește 5 MB", true);
  await onchange(picked);
}) }));

/* Bank statement import */

const csvFields = [["date", "Data"], ["amount", "Suma cu semn"], ["debit", "Debit (ieșiri)"], ["credit", "Credit (intrări)"], ["name", "Nume partener"], ["iban", "IBAN"], ["reference", "Referință"], ["details", "Detalii"]];

export function statementImport(holder, account, currency, reload, online = false) {
  const result = el("div", { class: "wide" });
  let chosen = null;
  let mapping = null;
  // A table file of an account in currency does not say which currency it is.
  const inCurrency = /^(5314|5124)/.test(account);
  const unit = field("Moneda", "currency", currency || "EUR", { size: "5", maxlength: 3 });
  const preview = async () => {
    propose(await api("POST", url("/bank-import/preview", { account, file: chosen.name, ...(mapping && { columns: JSON.stringify(mapping) }) }), chosen));
  };
  /** What a statement proposes, of a file or of a service. */
  const propose = (data) => {
    if (data.format === "CSV") {
      // The columns of a table file are chosen by the user.
      const selects = csvFields.map(([key, label]) => choice(label, key, [["", "Nepreluat"], ...data.columns.map((c) => [c, c])], data.mapping[key] ?? ""));
      const columns = el("div", { class: "bar" }, ...selects, button("Aplic coloanele", async () => { mapping = values(columns); await preview(); }));
      result.replaceChildren(columns);
    } else result.replaceChildren();
    result.append(...data.notes.map((note) => el("p", { class: "note" }, note)));
    if (!data.proposals.length) {
      result.append(el("p", { class: "note" }, data.format === "CSV" ? "Alegeți coloana datei și a sumei." : "Extrasul nu are operațiuni."));
      return;
    }
    const chooser = el("div");
    /** The open invoices of the partner of one line, to choose and to share its sum on. */
    const invoices = async (row) => {
      const { direction, id, name } = row.p.partner;
      const open_ = await book("GET", `/open-documents${query({ direction, partner: id })}`);
      const sign = row.p.incoming === (direction === "out") ? 1 : -1;
      const before = row.settled.map((s) => ({ document: { id: s.document }, amount: s.amount }));
      const chosen_ = settlePanel(open_, () => sign * cents(row.p.amount), direction === "in", false, before);
      chooser.replaceChildren(el("h2", {}, `Facturi: ${name}, ${money(row.p.amount)}`), chosen_.node,
        el("div", { class: "bar" }, button("Accept", () => {
          row.settled = chosen_.lines();
          row.shown.textContent = row.settled.map((s) => `${open_.find((d) => d.id === s.document)?.number} (${money(s.amount)})`).join(", ");
          row.settle.checked = row.settled.length > 0;
          chooser.replaceChildren();
        }), button("Renunț", () => chooser.replaceChildren())));
    };
    const rows = data.proposals.map((p) => ({
      p,
      settled: p.documents.map((d) => ({ document: d.document, amount: d.amount })),
      shown: el("span", {}, p.documents.map((d) => `${d.number} (${money(d.amount)})`).join(", ")),
      tick: tickBox(`Preluat ${p.reference || p.amount}`, !p.recorded),
      account: small(`Cont ${p.reference || p.amount}`, p.account, { list: "account-list" }),
      settle: tickBox(`Stinge facturile ${p.reference || p.amount}`, true),
      explanation: small(`Explicație ${p.reference || p.amount}`, "", { placeholder: p.documents.length ? "automată" : p.details.slice(0, 40), size: "30" }),
    }));
    result.append(
      el("p", { class: "note" }, `${data.format} ${data.iban || ""} ${data.currency || ""}${data.opening === null ? "" : ` | sold inițial ${money(data.opening)}`}${data.closing === null ? "" : ` | sold final ${money(data.closing)}`}`),
      table(["Preluat", "Data", "Încasare", "Plată", "Partener recunoscut", "Cont", "Facturi", "Stinge", "Explicație", "Detalii din extras"], rows.map((row) => {
        const { p, tick, account: own, settle, explanation, shown } = row;
        const choose = p.partner ? button("Facturi...", () => invoices(row), { "aria-label": `Facturi ${p.reference || p.amount}` }) : "";
        return [tick, roDate(p.date), p.incoming ? money(p.amount) : "", p.incoming ? "" : money(p.amount),
          p.partner?.name ?? (p.name ? `${p.name} (nerecunoscut)` : ""), own,
          el("div", {}, shown, choose), p.partner ? settle : "", explanation,
          `${p.recorded ? "Există deja o linie cu aceeași dată și sumă. " : ""}${p.reference} ${p.details}`];
      })),
      chooser,
      el("div", { class: "bar" }, button("Î_nregistrez operațiunile bifate", async () => {
        const lines = rows.filter((r) => r.tick.checked).map(({ p, account: own, settle, explanation, settled }) => {
          // A changed account is not the partner's one any more.
          const partner = p.partner && own.value.trim() === p.account ? p.partner.id : null;
          return {
            date: p.date, amount: p.amount, incoming: p.incoming, account: own.value.trim(), partner, number: p.reference.slice(0, 30),
            explanation: explanation.value.trim() || (partner && settled.length ? "" : p.details.slice(0, 200)),
            settle: partner && settle.checked ? settled : [],
          };
        });
        if (!lines.length) return say("Bifați operațiunile de preluat", true);
        const made = await book("POST", "/bank-import", { account, currency: data.currency || (inCurrency ? unit.querySelector("input").value.toUpperCase() : ""), lines });
        await reload();
        say(`Linii înregistrate: ${made}`);
      }, { class: "main" })));
  };
  const file = filePicker("Extras de cont", ".sta,.mt940,.940,.txt,.tsv,.tab,.xml,.csv,.dbf,.xlsx,.xls", async (picked) => {
    chosen = picked;
    mapping = null;
    await preview();
  });
  holder.replaceChildren(el("h2", {}, `Import extras de cont în ${account}`),
    el("p", { class: "note" }, "MT940, camt.053 sau XML de încasări / plăți, CSV, DBF, XLS sau XLSX (bănci, curieri, procesatori de plăți). Fișierele cunoscute se recunosc după numele coloanelor; pentru celelalte alegeți coloanele. Nimic nu se înregistrează până nu apăsați butonul."),
    el("div", { class: "bar" }, el("label", {}, "Fișier", file),
      button("Import date (XML încasări / plăți)", () => { app.imports = { kind: "receipts" }; return open("importData"); }),
      button("Închid", () => holder.replaceChildren()), inCurrency ? unit : null),
    ...(online ? [courierBar(account, propose)] : []),
    result);
}

/* Documents of the register lines */

/** The buttons under a cash, bank or settlement register. */
export function cashButtons(holder, { name, account, data, day, line, reload, print, currency = "", foreign = false }) {
  const cash = name === "cash";
  const paper = (work) => async () => {
    const chosen = line();
    if (!chosen) return say("Selectați o linie", true);
    await work(await book("GET", `/print/cash/${chosen.id}`), chosen.id);
  };
  const ask_ = (title, fields, print) => panel(holder, title, fields, (v) => printSheet(print(v)), "_Tipărire");
  const printRegister = () => {
    const title = { cash: "Registrul de casă", bank: "Jurnal de bancă", advances: "Jurnal de deconturi" }[name];
    const withLines = data.days.filter((d) => data.lines.some((l) => l.date === d.date));
    ask_(title, [choice("Tipăresc", "what", [["day", day() ? `Ziua ${roDate(day())}` : "Ziua selectată"], ["period", "Toată perioada"]], "day"),
      check("Fiecare zi pe pagină separată", "pages", true), field("Titlu", "title", title),
      field("Prima semnătură", "first", cash ? "Casier" : "Întocmit"), field("A doua semnătură", "second", "Compartiment financiar-contabil")],
    (v) => registerSheet(account, data, v.what === "day" ? withLines.filter((d) => d.date === day()) : withLines, v));
  };
  const receipt = paper((d) => {
    if (!d.incoming) return say("Chitanța se emite pentru o încasare", true);
    const from = d.partner;
    ask_("Chitanță", [field("Client", "name", from?.name ?? d.explanation), field("CUI / CNP", "tax_code", from?.tax_code ?? ""), field("Nr. Reg. Com.", "trade_register", from?.trade_register ?? ""),
      field("Județ", "county", from?.county ?? ""), field("Localitate", "city", from?.city ?? ""), field("Sediu", "address", from?.address ?? ""),
      field("Număr", "number", d.number), field("Explicație", "what", settlesText(d)), field("Informații suplimentare 1", "note_1"), field("Informații suplimentare 2", "note_2")],
    (v) => receiptSheet(d, v));
  });
  // The places are kept by this browser, which knows its printer.
  const preprinted = paper((d) => {
    if (!d.incoming) return say("Chitanța se emite pentru o încasare", true);
    const saved = JSON.parse(localStorage.getItem("libreconta-receipt") ?? "{}");
    ask_("Chitanță pe formular tipizat (poziții în mm: stânga;sus)", [
      field("Deplasare spre dreapta", "dx", saved.dx ?? "0", { inputmode: "decimal" }), field("Deplasare în jos", "dy", saved.dy ?? "0", { inputmode: "decimal" }),
      ...receiptPlaces.map(([key, label, x, y]) => field(label, `place_${key}`, saved.places?.[key]?.join(";") ?? `${x};${y}`)),
      check("Tipăresc și numărul și data (formularul nu le are pretipărite)", "numbered", saved.numbered ?? true)],
    (v) => {
      const layout = {
        dx: Number(typed(v.dx)) || 0, dy: Number(typed(v.dy)) || 0, numbered: v.numbered,
        places: Object.fromEntries(receiptPlaces.map(([key, , x, y]) => {
          const [left, top] = v[`place_${key}`].split(";").map(Number);
          return [key, [Number.isFinite(left) ? left : x, Number.isFinite(top) ? top : y]];
        })),
      };
      localStorage.setItem("libreconta-receipt", JSON.stringify({ ...layout, dx: v.dx, dy: v.dy }));
      return preprintedReceipt(d, layout);
    });
  });
  const disposition = paper((d) => ask_("Dispoziție de plată / încasare",
    [field("Numele și prenumele", "name", payee(d)), field("Act de identitate (tip)", "card"), field("Seria", "series"), field("Numărul", "card_number"),
      field("Funcția (calitatea)", "function"), field("Scopul", "purpose", d.settles.length ? `Factura ${d.settles.join(", ")}` : d.explanation)], (v) => dispositionSheet(d, v)));
  const transfer = paper((d) => ask_("Notă de transfer numerar", [field("Explicație", "purpose", d.explanation), field("Delegat", "delegate")], (v) => transferSheet(d, v)));
  const order = paper(async (d, entry) => {
    const firm = (await api("GET", "/api/companies")).find((c) => c.code === app.firm.code);
    const own = [["1", firm.iban_1, firm.bank_1], ["2", firm.iban_2, firm.bank_2]].filter(([, iban]) => iban);
    const form = ask_("Ordin de plată", [
      choice("Contul plătitorului", "own", own.map(([n, iban, bank]) => [n, `${bank} ${iban}`]), "1"),
      field("Număr", "number", d.number),
      field("Reprezentând", "details", d.settles.length ? `Factura ${d.settles.join(", ")}` : d.explanation),
      field("Nr. de evidență a plății (trezorerie)", "evidence"),
      field("Cod BIC plătitor", "payer_bic"), field("Cod BIC beneficiar", "payee_bic"),
      choice("Tipul transferului", "urgent", [["no", "Normal"], ["yes", "Urgent"]], "no"),
      formatChoice()],
    (v) => {
      const second = v.own === "2";
      return paymentOrderSheet(d, { iban: second ? firm.iban_2 : firm.iban_1, bank: second ? firm.bank_2 : firm.bank_1 }, v);
    });
    form.querySelector(".bar").append(button("Fișier pentru bancă", () => {
      const v = values(form);
      // A file takes only digits for the number of the order.
      const number = /^\d{1,11}$/.test(v.number) ? v.number : "";
      return download(`/treasury/lines/${entry}/payment-file`, { format: v.format, own: v.own, details: v.details, evidence: v.evidence, urgent: v.urgent === "yes", number });
    }));
  });
  const loan = paper((d) => ask_("Contract de creditare", [
    field("Număr contract", "number", d.number), field("Creditor (nume și prenume)", "name", d.partner?.name ?? d.explanation),
    field("CNP", "cnp"), field("Act de identitate (seria, numărul)", "card"), field("Calitatea", "position"), field("Domiciliul", "address"),
    field("Durata (luni)", "months", "", { inputmode: "numeric" }), field("Dobândă % pe an", "interest", "0", { inputmode: "decimal" })],
  (v) => loanSheet(d, v)));
  return el("div", { class: "bar" },
    button("_Tipărire", print ?? printRegister),
    // A statement of the bank does not concern an advance in currency.
    ...(name === "advances" && foreign ? [] : [button("Import extras", () => statementImport(holder, account, currency, reload, name === "bank"))]),
    ...(cash ? [
      ...(data ? [button("Monetar", () => {
        const chosen = data.days.find((d) => d.date === day());
        return chosen ? cashCount(account, chosen) : say("Selectați o zi", true);
      })] : []),
      button("Chitanță", receipt), button("Chitanță tipizată", preprinted), button("Dispoziție", disposition), button("Notă de transfer", transfer)] : []),
    ...(name === "bank" && data ? [button("Ordin de plată", order)] : []),
    ...(name === "advances" ? [button("Decont de cheltuieli", () => expenseDialog(holder, account, line()?.date ?? day(), foreign))] : []),
    ...(name === "advances" ? [] : [button("Contract de creditare", loan)]));
}

/* Quick search and adding of partners and articles */

const plain = (text) => text.toLocaleLowerCase("ro").normalize("NFD").replace(/[̀-ͯ]/g, "").trim();
const digits = (text) => text.replace(/\D/g, "");

/** The record that the typed text names: by code, fiscal code or barcode, then by name. */
function lookupBy(rows, text) {
  const wanted = plain(text);
  const code = digits(text);
  const named = rows.filter((r) => plain(r.name).startsWith(wanted));
  return rows.find((r) => plain(r.code) === wanted || r.barcode === text.trim() || (code.length >= 4 && r.tax_code && digits(r.tax_code) === code))
    ?? rows.find((r) => plain(r.name) === wanted) ?? (named.length === 1 ? named[0] : null);
}

function quick(label, placeholder, list, found, missing) {
  const id = `quick-${label.replace(/\W+/g, "-")}`;
  const input = el("input", { "aria-label": label, list: id, placeholder, autocomplete: "off", onkeydown: guarded(async (event) => {
    if (event.key !== "Enter" && event.key !== "Tab") return;
    const text = event.target.value.trim();
    if (!text) return;
    // Enter chooses the record; the form must not move on by itself.
    if (event.key === "Enter") {
      event.preventDefault();
      event.stopPropagation();
    }
    const record = lookupBy(list(), text);
    if (record) {
      event.target.value = "";
      return found(record);
    }
    await missing(text);
  }) });
  const options = el("datalist", { id });
  input.addEventListener("focus", () => options.replaceChildren(...list().slice(0, 2000).map((r) => el("option", { value: r.name }, `${r.code} ${r.tax_code ?? ""}`))));
  return el("label", {}, label, input, options);
}

/** A window that adds a record without leaving the document. */
function adding(title, nodes, save) {
  const form = el("form", { class: "form" }, ...nodes);
  const dialog = window_(title, form, el("div", { class: "bar" },
    button("_Salvez", async () => { await save(values(form)); dialog.close(); }, { class: "main" }),
    button("_Renunț", () => dialog.close())));
  form.addEventListener("submit", (e) => e.preventDefault());
  return form;
}

/** A search over the partners of a select; an unknown one can be added. */
export function partnerSearch(select, partners, direction) {
  const noun = direction === "in" ? "furnizor" : "client";
  const choose = (partner) => {
    if (![...select.options].some((o) => o.value === String(partner.id))) select.append(el("option", { value: partner.id }, `${partner.code} ${partner.name}`));
    select.value = String(partner.id);
    select.dispatchEvent(new Event("change", { bubbles: true }));
    select.focus();
  };
  const missing = async (text) => {
    if (!(await ask(`Acest ${noun} nu este introdus. Îl adăugăm?`))) return;
    const code = digits(text).length >= 4 && digits(text).length >= text.replace(/\s/g, "").length - 2;
    const side = direction === "in" ? "suppliers" : "customers";
    let fetched = false;
    const form = adding(`${noun[0].toUpperCase()}${noun.slice(1)} nou`, [
      field("Denumire", "name", code ? "" : text), field("Cod fiscal / CNP", "tax_code", code ? text.toUpperCase() : ""), field("Țara", "country", "RO", { maxlength: 2 }),
      field("Județ", "county"), field("Localitate", "city"), field("Adresa", "address"), field("Nr. Reg. Com.", "trade_register")],
    async (v) => {
      let saved = await book("POST", `/${side}`, v);
      // The check of a partner with data of the register is recorded with its date.
      if (fetched) saved = await recordCheck(side, saved);
      partners.push(saved);
      choose(saved);
    });
    const fill = guarded(async () => { fetched = await fillFromRegister(form); });
    form.querySelector("[name=tax_code]").addEventListener("change", fill);
    if (code) await fill();
  };
  // The same question for a name typed in the field of the partner itself.
  select.unknown = guarded(missing);
  const search = quick(`Caută ${noun}`, "cod, nume sau cod fiscal", () => partners, choose, missing);
  // Its grey words show whole.
  search.querySelector("input").classList.add("partner-find");
  return search;
}

/**
 * A typed name or code that belongs to one article is that article, as in the reference program. Left as a free
 * line, it would take nothing out of the stock and have no cost.
 */
export function articleByName(form, items, types, choose) {
  const name = form.querySelector("[name=name]");
  const usable = new Set(types.map((t) => t.code));
  const known = items.filter((i) => !i.blocked && usable.has(i.item_type));
  form.querySelector("#line-names").prepend(...known.map((i) => el("option", { value: i.name }, i.code)));
  name.addEventListener("change", () => {
    if (name.readOnly || form.querySelector("[name=item]").value) return;
    const typed_ = name.value.trim();
    const lower = typed_.toLocaleLowerCase("ro");
    const same = typed_ ? known.filter((i) => i.code === typed_ || i.name.trim().toLocaleLowerCase("ro") === lower) : [];
    if (same.length === 1) choose(same[0]);
  });
}

/** A search over the articles of a line form; an unknown one can be added. */
export function itemSearch(items, types, usable, choose, select) {
  const missing = async (text) => {
    if (!(await ask("Acest articol nu este introdus. Îl adăugăm?"))) return;
    const allowed = types.filter((t) => t[usable]);
    adding("Articol nou", [
      field("Denumire", "name", text), choice("Tip", "item_type", allowed.map((t) => [t.code, `${t.code} ${t.name}`]), allowed[0]?.code),
      field("UM", "unit", "BUC", { list: "unit-list" }), field("TVA %", "vat", "21", { inputmode: "decimal" })],
    async (v) => {
      const saved = await book("POST", "/items", { name: v.name, item_type: v.item_type, unit: v.unit, vat: v.vat || null });
      items.push(saved);
      choose(saved);
    });
  };
  if (select) select.unknown = guarded(missing);
  return quick("Caută articol", "cod, cod de bare sau denumire", () => items.filter((i) => !i.blocked), choose, missing);
}

/* Line import */

const lineFields = { code: "Cod articol", barcode: "Cod de bare", name: "Denumire", unit: "UM", quantity: "Cantitate", price: "Preț unitar", value: "Valoare", total: "Total cu TVA", rate: "Cota TVA", vat: "TVA",
  account: "Cont", notes: "Informații suplimentare", sale_price: "Preț vânzare", tariff: "Poziție tarifară", transport: "Transport", duty: "Taxe vamale", commission: "Comision vamal",
  excise: "Accize", vat_base: "Bază TVA", deductibility: "Nedeductibil (I / N50)", activity: "Activitate" };

/** Articles and quantities of one document from a table file. */
export function lineImport(holder, document_, warehouses, account, reload) {
  const result = el("div", { class: "wide" });
  const places = warehouses.filter((w) => w.kind === "quantity");
  const settings = el("div", { class: "bar" },
    lookup("Gestiunea articolelor", "warehouse", places, places[0]?.id),
    field("Cont pentru articole necunoscute", "account", account, { list: "account-list" }));
  let chosen = null;
  let mapping = {};
  const send = (preview) => api("POST", url(`/documents/${document_.id}/line-import`,
    { file: chosen.name, preview, options: JSON.stringify({ mapping, warehouse: idOrNull(values(settings).warehouse), account: values(settings).account }) }), chosen);
  const show = async () => {
    const report = await send(true);
    const selects = el("div", { class: "form" }, ...report.fields.map((key) => choice(lineFields[key], key, [["", "Nepreluat"], ...report.columns.map((c) => [c, c])], report.mapping[key] ?? "")));
    selects.addEventListener("change", guarded(async () => { mapping = values(selects); await show(); }));
    result.replaceChildren(selects,
      el("p", { class: "note" }, report.lines ? `Linii: ${report.lines}, articole recunoscute: ${report.matched}${report.unmatched.length ? `. Linii fără articol: ${report.unmatched.join(", ")}` : ""}` : "Alegeți coloanele denumirii și cantității."),
      el("div", { class: "bar" }, button("Import", async () => {
        const made = await send(false);
        await reload();
        say(`Linii importate: ${made.lines}`);
      }, { class: "main", disabled: !report.lines })));
  };
  const file = filePicker("Fișier cu linii", ".xlsx,.csv,.txt,.dbf", async (picked) => { chosen = picked; mapping = {}; await show(); });
  holder.replaceChildren(el("h2", {}, `Import linii în ${document_.number}`),
    el("div", { class: "bar" }, el("label", {}, "Fișier (XLSX, CSV, TXT, DBF)", file), button("Închid", () => holder.replaceChildren())),
    settings, result);
}

/* Storno links */

/** A negative document and the invoices it takes back: links before validation, then settlement. */
export async function stornoPanel(holder, document_, reload) {
  const state = await book("GET", `/documents/${document_.id}/storno-targets`);
  const unit = state.currency ?? "lei";
  const left = -Number(document_.validated ? state.unpaid : state.total);
  const summary = el("p", { class: "note" });
  const rows = state.targets.filter((t) => !document_.validated || Number(t.unpaid) > 0).map((t) => ({
    t,
    tick: tickBox(`Leg ${t.number}`, t.linked !== null),
    amount: small(`Achitat ${t.number}`, t.linked && Number(t.linked) ? t.linked : "", { inputmode: "decimal" }),
  }));
  const lines = () => rows.filter((r) => r.tick.checked || r.amount.value.trim()).map((r) => ({ document: r.t.id, amount: typed(r.amount.value || "0") }));
  const update = () => {
    const settled = lines().reduce((s, l) => s + cents(l.amount), 0);
    summary.textContent = `Suma de stornat: ${money(left.toFixed(2))} ${unit} | Stinsă: ${money((settled / 100).toFixed(2))} | Rămasă: ${money((left - settled / 100).toFixed(2))}`;
  };
  for (const row of rows) {
    row.amount.addEventListener("input", update);
    row.tick.addEventListener("change", () => {
      const others = lines().filter((l) => l.document !== row.t.id).reduce((s, l) => s + cents(l.amount), 0);
      const share = Math.max(0, Math.min(cents(row.t.unpaid), Math.round(left * 100) - others));
      row.amount.value = row.tick.checked && share ? (share / 100).toFixed(2) : "";
      update();
    });
  }
  // With nothing linked yet, the oldest open invoice of just this sum comes ticked, as in the reference program.
  const same = [...rows].filter((r) => cents(r.t.unpaid) === Math.round(left * 100)).sort((a, b) => a.t.date.localeCompare(b.t.date))[0];
  if (same && !rows.some((r) => r.tick.checked)) {
    same.tick.checked = true;
    same.tick.dispatchEvent(new Event("change"));
  }
  update();
  holder.replaceChildren(el("h2", {}, `Reglare stornare ${document_.number}`),
    el("p", { class: "note" }, document_.validated ? "Sumele se sting acum, fără bani." : "Sumele se sting la validare. Factura fără sumă rămâne doar legată."),
    table(["Ok", "Data", "Nr. factură", "Cont", `Total (${unit})`, `Neachitat (${unit})`, "Suma stinsă"],
      rows.map(({ t, tick, amount }) => [tick, roDate(t.date), t.number, t.account, money(t.total), money(t.unpaid), amount])),
    summary,
    el("div", { class: "bar" },
      button("_Salvez", async () => {
        const chosen = lines();
        const settled = chosen.reduce((s, l) => s + cents(l.amount), 0);
        if (settled && settled !== Math.round(left * 100) && !await ask("Suma rămasă este diferită de 0. Continuați?")) return;
        if (document_.validated) await book("POST", `/documents/${document_.id}/settlement`, chosen.filter((l) => Number(l.amount)));
        else await book("PUT", `/documents/${document_.id}/storno-links`, chosen);
        await reload();
        say(document_.validated ? "Stornarea a fost reglată" : "Legătura a fost salvată");
      }, { class: "main" }),
      button("_Renunț", () => holder.replaceChildren())));
}
