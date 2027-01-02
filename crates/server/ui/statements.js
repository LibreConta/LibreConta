// Financial statements: forms 10, 20, 30 and 40 with their correlations and versions.
import { fileField } from "./file-field.js";
import { declarationButtons, fieldsForm, hasReader } from "./files.js";
import { notesPages, printNotes } from "./statement-notes.js";
import { group, sheet } from "./statement-table.js";
import { app, ask, book, button, check, choice, counted, date, el, field, grid, guarded, open, query, roDate, say, show, text, until, values, flag } from "./ui.js";

const entities = [["", "După indicatori"], ["micro", "Microentitate"], ["small", "Entitate mică"], ["large", "Entitate mijlocie sau mare"]];
const tabs = [["general", "Informații generale"], ["F10", "10. Bilanț"], ["F20", "20. Cont de profit / pierdere"], ["F30", "30. Date informative"], ["F40", "40. Situația activelor imobilizate"], ["notes", "Note explicative"], ["versions", "Versiuni"]];
// The codes of ANAF's structure document for the yearly statements.
const capacities = [["", "-"], ["11", "11 Director economic"], ["12", "12 Contabil șef"], ["13", "13 Altă persoană împuternicită, potrivit legii"], ["21", "21 Persoană fizică autorizată, membră CECCAR"], ["22", "22 Persoană juridică autorizată, membră CECCAR"]];
const ownerships = [["", "-"], ["35", "35 Societate cu răspundere limitată"], ["34", "34 Societate pe acțiuni"], ["31", "31 Societate în nume colectiv"], ["32", "32 Societate în comandită simplă"], ["33", "33 Societate în comandită pe acțiuni"], ["36", "36 Societate agricolă"],
  ["11", "11 Regie autonomă"], ["12", "12 Societate cu capital integral de stat"], ["13", "13 Institut național de cercetare-dezvoltare"], ["14", "14 Companie sau societate națională"], ["15", "15 Filială a unei societăți cu capital integral de stat"], ["16", "16 Altă unitate economică de stat"],
  ["21", "21 Capital de stat autohton și străin (stat sub 50%)"], ["22", "22 Capital de stat, privat autohton și străin (stat sub 50%)"], ["23", "23 Capital de stat și privat autohton (stat sub 50%)"], ["24", "24 Capital de stat și privat străin (stat sub 50%)"],
  ["25", "25 Capital de stat autohton și străin (stat cel puțin 50%)"], ["26", "26 Capital de stat, privat autohton și străin (stat cel puțin 50%)"], ["27", "27 Capital de stat și privat autohton (stat cel puțin 50%)"], ["28", "28 Capital de stat și privat străin (stat cel puțin 50%)"], ["29", "29 Filială a unei societăți cu capital de stat de peste 50%"],
  ["37", "37 Societate cu capital de stat, privatizată în anul de raportare"], ["41", "41 Cooperativă de consum"], ["42", "42 Cooperativă meșteșugărească"], ["43", "43 Cooperativă sau asociație agricolă netransformată"], ["44", "44 Cooperativă de credit"], ["50", "50 Societate a unei organizații politice sau obștești"]];
const lists = { capacity: capacities, ownership: ownerships };
// What the reference program proposes until something else is saved: the economic director, a limited company.
const presets = { capacity: "11", ownership: "35" };
// What only the file for ANAF asks, kept for each year.
const fileFields = [["approved", "Situațiile financiare au fost aprobate potrivit legii", "check"], ["author_code", "Cod fiscal al celui care a întocmit (membru CECCAR)"],
  ["audit", "Auditare", [["", "Fără"], ["1", "Obligație legală de auditare"], ["2", "Auditare voluntară"], ["3", "Verificare de către cenzori"]]], ["internal_audit", "Are audit intern", "check"],
  ["auditor", "Auditor (nume sau firmă)"], ["auditor_number", "Nr. în registrul auditorilor"], ["auditor_code", "Cod fiscal al auditorului"], ["lei_code", "Cod LEI"],
  ["caen_year", "Clasificarea codului CAEN", [["", "CAEN 2025"], ["2024", "CAEN 2024"]]], ["large_taxpayer", "Mare contribuabil (depune la București)", "check"], ["public_interest", "Entitate de interes public", "check"], ["branch", "Sucursală", "check"], ["interest_group", "Grup de interes economic", "check"]];
const generalFields = [["administrator", "Administrator (nume și prenume)"], ["prepared_by", "Întocmit (nume și prenume)"], ["capacity", "Calitatea celui care a întocmit"], ["professional_number", "Nr. în organismul profesional"], ["ownership", "Forma de proprietate"], ["caen_effective", "CAEN efectiv desfășurat"], ["average_employees", "Număr mediu de salariați"], ["contact_last_name", "Reprezentant SAF-T: nume"], ["contact_first_name", "Reprezentant SAF-T: prenume"], ["phone", "Telefon"]];
const state = () => (app.financials ||= { end: `${until().slice(0, 4)}-12-31`, entity: "", tab: "general", page: 0, note: 1 });
const redraw = () => open("statements");

async function general(data) {
  const { statement, company } = data;
  const current = await book("GET", "/statements/data");
  const form = el("form", { class: "form" },
    choice("Tip entitate", "entity", entities, current.entity ?? ""),
    ...generalFields.map(([key, label]) => (lists[key] ? choice(label, key, lists[key], current[key] || presets[key]) : field(label, key, current[key] ?? ""))));
  form.append(el("div", { class: "bar" }, button("_Salvez datele", async () => {
    const read = values(form);
    await book("PUT", "/statements/data", { ...read, entity: read.entity || null, average_employees: read.average_employees ? Number(read.average_employees) : null });
    state().entity = read.entity;
    await redraw();
    say("Datele generale au fost salvate");
  }, { class: "main" })));
  const year = statement.end.slice(0, 4);
  const kept = await book("GET", `/declarations/statements/${year}`);
  const list = (title, items, style) => (items.length ? [el("h2", {}, title), el("ul", {}, ...items.map((t) => el("li", { class: style }, t)))] : []);
  const figure = (code, row, column) => group(statement.forms.find((f) => f.code === code).rows.find((r) => r.code === row)?.values[column] ?? 0);
  const full = statement.entity === "large";
  const assets = statement.forms[0].rows.filter((r) => (full ? ["025", "041", "042"] : ["004", "009", "010"]).includes(r.code)).reduce((sum, r) => sum + (r.values[1] ?? 0), 0);
  return [el("div", { class: "sheets" },
    el("div", {},
      el("p", {}, `Totalul activelor: ${group(assets)} lei`), el("p", {}, `Cifra de afaceri netă: ${figure("F20", "001", 1)} lei`),
      el("p", {}, `Nr. mediu de salariați: ${figure("F30", "019", 1)}`),
      el("p", {}, `${company.name}, cod fiscal ${company.tax_code}, CAEN ${company.caen || "necompletat"}`),
      el("p", { class: "note" }, `Formularele din ${statement.order}. Categoria după indicatori: ${entities.find(([k]) => k === statement.suggested)[1]}.`),
      form,
      el("details", { open: Object.keys(kept).length > 0 }, el("summary", {}, `Date pentru fișierul ANAF, anul ${year}`), fieldsForm("datele fișierului", "statements", year, fileFields, kept, redraw)),
      el("p", { class: "warned" }, "ATENȚIE! Verificați sumele și corectați corelațiile marcate cu roșu. Diferențele de rotunjire se corectează manual, în căsuțele cu sume calculate din conturi, nu în totaluri.")),
    el("div", {},
      grid([{ title: "Corelații (cele marcate cu roșu nu sunt îndeplinite)", show: (c) => c.rule, tip: (c) => c.rule }, { title: "Ce nu corespunde", class: "how", show: (c) => c.detail }], [...statement.checks].sort((x, y) => Number(x.ok) - Number(y.ok)), { rowClass: (c) => (c.ok ? "" : "bad") }),
      ...list("De rezolvat", statement.problems, "bad"), ...list("Atenționări", statement.warnings, "")))];
}

/** A form as one table, or form 30 with the pages that it has in the order of ANAF. */
function page(statement, code) {
  const s = state();
  const form = statement.forms.find((f) => f.code === code);
  const place = { end: statement.end, entity: statement.entity, form: code };
  const table = (rows, titles) => sheet({ rows, titles, place, title: form.title, reload: redraw });
  if (!form.pages.length) return [table(form.rows, form.columns)];
  const at = Math.min(s.page, form.pages.length - 1);
  return [
    el("div", { class: "bar tabs pages" }, ...form.pages.map((p, n) => button(p.text, async () => { s.page = n; await redraw(); }, { "aria-pressed": String(n === at) }))),
    // The rows on the shares of the capital have two columns more than their page.
    table(form.rows.filter((r) => r.page === at), form.columns.map((_, n) => form.pages[at].columns[n] ?? "")),
  ];
}

// The buttons at the foot, in the order and with the names of the reference program; the last one is our own.
const papers = [["inactivity", "Declarație de inactivitate"], ["administrator", "Raportul administratorului"], ["meeting", "Hotărâre AGA"], ["distribution", "Distribuire dividende", "Repartizarea profitului sau acoperirea pierderii"], ["responsibility", "Declarație de răspundere", "Declarația de răspundere a administratorului"], ["owners", "Beneficiari reali"]];

/** A draft filled from the books; it can be changed before printing. */
function documents(statement) {
  const body = el("textarea", { rows: 26, cols: 100, "aria-label": "Textul documentului", class: "prose" });
  const printed = el("pre", { class: "printout document" });
  body.addEventListener("input", () => { printed.textContent = body.value; });
  const make = async (paper) => {
    const draft = await book("GET", `/statements/paper${query({ paper, end: statement.end, entity: statement.entity })}`);
    body.value = printed.textContent = draft.body;
  };
  if (state().paper) make(state().paper).catch((error) => say(error.message, true));
  return [
    el("div", { class: "bar" }, button("_Tipărire", () => print())),
    body, printed,
  ];
}

async function versions(statement) {
  const saved = await book("GET", "/statements/versions");
  const below = el("div");
  let selected = null;
  const table = grid([{ title: "Nr.", show: (v) => v.id }, date("Data situațiilor", "end"), { title: "Tip entitate", show: (v) => entities.find(([k]) => k === v.entity)[1] }, text("Salvată la", "saved_at"), text("Ordin", "source"), text("Observații", "note")], saved, {
    onselect: guarded(async (v) => {
      selected = v;
      const cells = await book("GET", `/statements/versions/${v.id}`);
      below.replaceChildren(el("h2", {}, `Versiunea ${v.id}`), grid([text("Formular", "form"), text("Rd.", "code"), { title: "Coloana", show: (c) => c.column + 1 }, { title: "Valoare", num: true, show: (c) => group(c.value) }, flag("Tastată", "typed")], cells.filter((c) => c.value !== 0)));
    }),
  });
  const note = el("input", { name: "note", placeholder: "Observații", "aria-label": "Observații versiune" });
  return [
    el("div", { class: "bar" }, note,
      button("Salvează _versiunea", async () => {
        await book("POST", "/statements/versions", { end: statement.end, entity: statement.entity, note: note.value });
        await redraw();
        say("Versiunea a fost salvată");
      }),
      button("Șterg versiunea", async () => {
        if (!selected || !await ask(`Ștergeți versiunea ${selected.id}?`)) return;
        await book("DELETE", `/statements/versions/${selected.id}`);
        await redraw();
      })),
    table, below,
  ];
}

/** The whole file in base64, without the prefix of the address. */
const base64 = (file) => new Promise((done, failed) => {
  const reader = new FileReader();
  reader.onload = () => done(reader.result.split(",")[1] ?? "");
  reader.onerror = () => failed(new Error("Fișierul nu poate fi citit"));
  reader.readAsDataURL(file);
});

async function statements(root) {
  const s = state();
  const archive = el("input", { type: "file", accept: ".zip", "aria-label": "Arhiva ZIP de atașat la PDF" });
  const data = await book("GET", `/statements${query({ end: s.end, ...(s.entity ? { entity: s.entity } : {}) })}`);
  const { statement } = data;
  // What is chosen stands on the first line, what is done with it on the second.
  const bar = el("div", { class: "bar" },
    field("Data situațiilor", "end", s.end, { type: "date" }),
    choice("Formulare pentru", "entity", entities, s.entity),
    check("Situații financiare interimare", "interim", statement.interim, { disabled: true, title: "O dată diferită de 31 decembrie face situațiile interimare" }),
    // The form of ANAF has a button of its own for it.
    ...(hasReader() ? [] : [el("label", {}, "Arhiva ZIP de atașat la PDF", fileField(archive))]),
    el("span", { class: "next-line" }),
    button("_Actualizare date", async () => {
      const held = statement.forms.some((form) => form.rows.some((row) => row.typed.includes(true)));
      if (held && await ask("Recalculez din balanță. Renunțați și la sumele scrise de mână, în formulare și în note?")) {
        await book("DELETE", `/statements/value${query({ end: statement.end, entity: statement.entity })}`);
      }
      await redraw();
    }, { title: "Recalculează din balanță. Sumele scrise de mână rămân; dacă există, programul întreabă dacă renunțați la ele." }),
    button("Actualizare formule", async () => {
      if (!await ask(`Reveniți la formulele standard? Formulele modificate de dvs. și sumele scrise de mână pentru ${roDate(statement.end)} se șterg.`)) return;
      const [formulas, sums] = await book("DELETE", `/statements/formulas${query({ entity: statement.entity, end: statement.end })}`);
      await redraw();
      say(formulas || sums ? `Formule refăcute: ${formulas}. Sume scrise de mână șterse: ${sums}.` : "Toate formulele sunt cele standard");
    }),
    ...declarationButtons(async () => {
      const file = await book("GET", `/statements/xml${query({ end: s.end, ...(s.entity ? { entity: s.entity } : {}) })}`);
      const zip = archive.files[0];
      return { ...file, archive: zip ? await base64(zip) : "" };
    }, { xml: false, form: () => ["/statements/form", { end: s.end, entity: s.entity || null }] }),
    button("Tipărire note explicative", () => printNotes(statement), { disabled: statement.entity === "micro", title: "Tipărește cele zece note ca un singur document" }));
  bar.addEventListener("change", guarded(async (event) => {
    if (event.target === archive) return;
    s[event.target.name] = event.target.value;
    await redraw();
  }));
  // Micro entities have no explanatory notes, as in the reference program.
  const micro = statement.entity === "micro";
  if (micro && s.tab === "notes") s.tab = "general";
  const made = { general: () => general(data), versions: () => versions(statement), papers: () => documents(statement), notes: () => notesPages(statement, s, redraw) };
  const content = await (made[s.tab] ?? (() => page(statement, s.tab)))();
  const failed = statement.checks.filter((c) => !c.ok).length;
  show(root, "Bilanț", bar,
    statement.interim ? el("p", {}, `Situații financiare interimare, 01.01 - ${roDate(statement.end)}`) : "",
    el("p", { class: failed || statement.problems.length ? "bad" : "note" }, `${entities.find(([k]) => k === statement.entity)[1]}: ${counted(failed, "o corelație neîndeplinită", "corelații neîndeplinite")}, ${counted(statement.problems.length, "o problemă", "probleme")}. Sumele sunt în lei.`),
    el("div", { class: "bar" }, ...tabs.map(([key, label]) => button(label, async () => { s.tab = key; await redraw(); }, { "aria-pressed": String(key === s.tab), disabled: micro && key === "notes" }))),
    ...content,
    el("div", { class: "bar" }, ...papers.map(([key, label, title]) => button(label, async () => { s.tab = "papers"; s.paper = key; await redraw(); }, { title }))));
}

export const statementScreens = { statements };
