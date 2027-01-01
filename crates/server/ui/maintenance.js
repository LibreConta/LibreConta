// "Întreținere BD": backup, restore, checks, code changes, copy and deletion.
import { api } from "./auth.js";
import { fileField } from "./file-field.js";
import { preferences, savePreferences } from "./general.js";
import { rateSourceBar } from "./online.js";
import { mailPane } from "./mail.js";
import { followTool } from "./files.js";
import { reportOf } from "./saga.js";
import { serverPane } from "./server.js";
import { forgetWidths } from "./widths.js";
import { forgetPlaces } from "./windows.js";
import { app, ask, book, button, call, check, choice, counted, el, field, grid, guarded, open, refresh, roDate, saveFile, say, show, values } from "./ui.js";

// The reference program's nine pages in its order, and "Societate" for the copy and deletion of companies.
const tabs = [["backup", "Salvare / Indexare"], ["restore", "Restaurare"], ["verify", "Verificare date"], ["advanced", "Avansat"], ["codes", "Modificare coduri"], ["general", "General"],
  ["mail", "Mail"], ["server", "Client-Server"], ["web", "WEB"], ["company", "Societate"]];
const checks = [["purchases", "Verificare Intrări"], ["sales", "Verificare Ieșiri"], ["entries", "Corectitudine articole contabile"], ["chart", "Verificare Plan de conturi"],
  ["assets", "Verificare Imobilizări"], ["stock", "Verificare stocuri"], ["identifiers", "Verificare ID-uri"]];
const codes = [["supplier", "Cod furnizor"], ["customer", "Cod client"], ["supplier-group", "Grupă furnizor"], ["customer-group", "Grupă client"], ["account", "Cont contabil"],
  ["warehouse", "Cod gestiune"], ["item", "Cod articol"], ["item-group", "Grupă articol"], ["activity", "Cod activitate"]];
const megabytes = (bytes) => `${(bytes / 1048576).toFixed(2)} MB`;
const base = (rest) => `/api/maintenance/${app.firm.code}/${rest}`;

const panes = {
  mail: mailPane,
  async backup() {
    const report = el("div");
    const last = el("p", { class: "note last-copy" });
    const copied = (made) => {
      last.textContent = made ? `Ultima copie salvată: ${roDate(made.made.slice(0, 10))} ${made.made.slice(11)}, în folderul „salv_bd/${app.firm.code}” din folderul de date al programului.`
        : "Nu există încă nicio copie salvată a societății.";
    };
    copied((await api("GET", base("archives")))[0]);
    // "Start" at the left with what it does under it, and where to at the right, as in the reference program.
    const form = el("form", { class: "saving" },
      el("div", {}, check("Salvare baza de date", "save", true), check("Reindexare fișiere", "index", true)),
      el("div", {}, field("Al doilea folder de salvare (cale completă pe calculatorul programului)", "second", app.secondFolder ?? ""),
        check("Salvează datele pentru toate firmele", "all", false),
        // It can lose data, so it does not look like the others.
        el("div", { class: "danger" }, check("Forțare reparare bază de date (numai după o cădere a sistemului; se pot pierde date)", "force", false))));
    form.firstChild.prepend(el("div", { class: "bar" },
      // Checks, then rebuilds the indexes and saves what is ticked, in that order.
      button("Pornesc _salvarea și reindexarea", async () => {
        const v = values(form);
        if (!v.save && !v.index && !v.force) return say("Bifați ce doriți să faceți", true);
        app.secondFolder = v.second;
        const repaired = v.force ? await api("POST", base("force-repair"), {}) : null;
        if (repaired) {
          const lost = repaired.lost.length ? `S-au pierdut date: ${repaired.lost.join("; ")}` : repaired.rebuilt ? "Datele au fost refăcute fără pierderi" : "Baza de date nu era stricată";
          report.replaceChildren(el("p", { class: "note" }, `Copia de dinainte de reparare: ${repaired.safety}. ${lost}`),
            ...(repaired.problems.length ? [el("ul", {}, ...repaired.problems.map((line) => el("li", {}, line)))] : []));
        }
        const found = await api("GET", base("verify"));
        if (v.index) await api("POST", base("compact"), {});
        const made = v.save ? await api("POST", "/api/maintenance/backup", { code: v.all ? "" : app.firm.code, second: v.second }) : [];
        const own = made.find((m) => m.code === app.firm.code);
        if (own) copied(own.archive);
        const done = [...made.map((m) => `Salvat: ${m.code} ${m.archive.name}`), ...(v.index ? ["Baza de date a fost compactată și reindexată"] : [])];
        const problems = found.length ? `\nVerificarea a găsit ${counted(found.length, "o problemă", "probleme")}: vedeți „Verificare date”.` : "";
        say(done.join("\n") + problems, found.length > 0);
      }, { class: "main" })));
    const days = field("Propune salvarea când datele sunt mai noi cu (zile; 99: niciodată)", "backup_days", app.options.backup_days, { inputmode: "numeric" });
    const interval = el("form", { class: "bar" }, days, button("Salvez intervalul", async () => {
      await book("PUT", "/company-options", { ...app.options, backup_days: values(interval).backup_days });
      await refresh();
      say("Intervalul a fost salvat");
    }));
    return [last, form, interval, report];
  },

  async restore() {
    const rows = await api("GET", base("archives"));
    let selected = null;
    const restored = async () => {
      // The restored books have their own settings.
      await refresh();
      app.restored = `Datele au fost restaurate (societatea ${app.firm.code}, ora ${new Date().toLocaleTimeString("ro-RO", { hour: "2-digit", minute: "2-digit" })}). Cele înlocuite sunt în lista de arhive.`;
      await open("maintenance");
      say(app.restored);
    };
    const chosen = (work) => () => (selected ? work(selected) : say("Selectați o arhivă", true));
    const file = el("input", { type: "file", accept: ".zip,.db", "aria-label": "Arhiva din alt loc" });
    return [
      app.restored ? el("p", { class: "good" }, app.restored) : null,
      el("p", { class: "note" }, `Arhivele sunt în folderul „salv_bd/${app.firm.code}” din folderul de date al programului, pe calculatorul care îl rulează.`),
      el("div", { class: "bar" },
        button("_Restaurează arhiva", chosen(async (a) => {
          await api("POST", base("restore"), { archive: a.name });
          await restored();
        })),
        button("_Descarcă", chosen(async (a) => {
          await saveFile(base(`archives/${encodeURIComponent(a.name)}`), a.name);
        })),
        button("Deschide dosarul cu arhivele", () => api("POST", base("folder"), {}))),
      grid([{ title: "Arhiva", show: (a) => a.name }, { title: "Mărime", num: true, show: (a) => megabytes(a.size), sort: (a) => a.size },
        { title: "Data și ora", show: (a) => a.made }], rows, { remember: (a) => { selected = a; } }),
      el("h2", {}, "Restaurare din alt loc"),
      el("div", { class: "bar" }, fileField(file), button("Restaurează fișierul", async () => {
        if (!file.files.length) return say("Alegeți fișierul arhivei", true);
        const { report } = await api("POST", base("restore-file"), file.files[0]);
        // An archive of SAGA C was taken over in place of the books, and compared.
        app.takenOver = report ?? null;
        await restored();
      })),
      el("p", { class: "note" }, "Merg arhivele LibreConta și arhivele ZIP făcute de SAGA C. Una din SAGA C ia locul datelor de acum ale societății, care rămân în lista de arhive."),
      app.takenOver?.code === app.firm.code ? reportOf(app.takenOver) : null,
    ];
  },

  async verify() {
    const result = el("div");
    const show_ = (found) => result.replaceChildren(found.length ? el("ul", {}, ...found.map((line) => el("li", {}, line))) : el("p", { class: "note" }, "Nu s-au găsit probleme."));
    return [el("div", { class: "bar" },
      ...checks.map(([which, label]) => button(label, async () => show_(await api("GET", base(`check?which=${which}`))))),
      button("_Verifică datele", async () => show_(await api("GET", base("verify"))), { class: "main" }),
      button("Repară identificatorii", async () => {
        const count = await api("POST", base("repair"), {});
        say(count ? `Identificatori reparați: ${count}` : "Identificatorii sunt în regulă");
      })),
      el("p", { class: "note" }, "Verificările arată diferențele, nu le repară. Valorile din articole se compară cu cele ale mișcărilor de stoc."), result];
  },

  async advanced() {
    const result = el("div");
    // A command is not a record: leaving the page does not ask to keep it.
    const command = el("textarea", { name: "sql", rows: 6, spellcheck: false, "aria-label": "Comandă SQL", oninput: (e) => e.stopPropagation() });
    const form = el("form", { class: "form" }, command);
    form.append(el("div", { class: "bar" },
      button("_Execută", async () => {
        const found = await api("POST", base("query"), { sql: command.value });
        result.replaceChildren(grid(found.columns.map((title, at) => ({ title, show: (row) => row[at] })), found.rows),
          el("p", { class: "note" }, `${found.rows.length} rânduri${found.cut ? " (mai sunt altele)" : ""}`));
      }, { class: "main" }),
      button("Eliminare diacritice", async () => {
        const count = await api("POST", base("diacritics"), {});
        await refresh();
        say(count ? `Au fost modificate ${count} denumiri și adrese` : "Nu există diacritice de eliminat");
      })));
    return [el("p", { class: "note" }, "Se folosește numai la indicația unui specialist. Comanda poate doar citi datele (SELECT)."),
      el("p", { class: "note" }, "„Eliminare NULL” nu are ce face aici: baza de date nu admite texte lipsă."), form, result];
  },

  server: serverPane,

  async web() {
    return [el("p", { class: "note" }, "Programul se folosește și în browser, de pe alte calculatoare, cu toate funcțiile. Pentru aceasta vedeți pagina „Client-Server”.")];
  },

  async codes() {
    const form = el("form", { class: "form" }, choice("Ce se modifică", "what", codes, "supplier"), field("Cod actual", "from", ""), field("Cod nou", "to", ""));
    const input = (name) => form.querySelector(`[name=${name}]`);
    form.append(el("div", { class: "bar" },
      button("_Execută", async () => {
        const v = values(form);
        await api("POST", base("recode"), v);
        await refresh();
        input("from").value = input("to").value = "";
        delete form.dataset.dirty;
        say("Codul a fost modificat");
      }, { class: "main" }),
      button("Curățare", async () => {
        const what = input("what").value;
        const unused = { supplier: "furnizorii nefolosiți", customer: "clienții nefolosiți", account: "conturile analitice nefolosite", item: "articolele nefolosite" }[what];
        if (!unused) return say("Se pot curăța furnizorii, clienții, conturile și articolele: alegeți unul la „Ce se modifică”", true);
        if (!(await ask(`Această operație șterge ${unused} din baza de date și nu se poate anula. Întâi se face o salvare a datelor. Continuați?`))) return;
        const done = await api("POST", base("cleanup"), { what });
        await refresh();
        say(`Au fost șterse ${done.removed}. Salvarea de dinainte: ${done.safety.name}`);
      }),
      button("Caută coduri dublate", async () => {
        const kind = input("what").value === "customer" ? "customer" : "supplier";
        const pair = await api("GET", base(`duplicates?kind=${kind}`));
        if (!pair) return say("Nu există terți cu același cod fiscal");
        input("what").value = kind;
        [input("from").value, input("to").value] = pair;
      })));
    return [el("p", { class: "note" }, "Dacă există codul nou, înregistrările trec pe el și codul vechi se șterge. Faceți întâi o salvare."), form];
  },

  async general() {
    const p = preferences();
    const form = el("form", { class: "form" },
      check("Fără sunete la operare", "quiet", p.quiet),
      check("Fereastra de tipărire (previzualizare, PDF, Excel, copii) înainte de imprimantă", "print_window", p.print_window),
      check("Cu salvarea dimensiunilor ecranelor și a coloanelor din tabele", "remember", p.remember),
      check("Maximizarea dimensiunii ecranelor după dimensiunea ferestrei principale", "maximized", p.maximized),
      check("Toate butoanele la vedere, fără liste „Mai multe”", "buttons", p.buttons),
      check("Situațiile pornesc pe intervalul de operare, nu pe luna curentă", "interval", p.interval),
      check("Afișez societățile pe ecranul principal, pentru selecție rapidă", "links", p.links),
      check("Societățile în ordine alfabetică", "sorted", p.sorted),
      check("Propun salvarea datelor și la ieșirea din cont", "backup_on_exit", p.backup_on_exit),
      check("După „Generare XML” se deschide DUKIntegrator pentru semnare, când declarația nu are erori sau atenționări", "sign_after", p.sign_after),
      choice("Mărimea literei", "size", [["", "Implicită (12)"], ["11", "11"], ["13", "13"], ["14", "14"], ["15", "15"], ["16", "16"], ["18", "18"]], p.size),
      choice("Fontul", "font", [["", "Implicit"], ["serif", "Cu serife"], ["monospace", "Cu lățime fixă"]], p.font));
    form.append(el("div", { class: "bar" }, button("Salvez preferințele", async () => {
      savePreferences({ ...preferences(), ...values(form) });
      await open("maintenance");
      say("Preferințele au fost salvate pe acest calculator");
    }, { class: "main" }),
    button("Refac dimensiunile ferestrelor și ale coloanelor", () => { forgetPlaces(); forgetWidths(); say("Ferestrele se deschid din nou cu dimensiunile inițiale"); })));
    const tool = await api("GET", "/api/maintenance/anaf-tool");
    const bar = el("progress", { hidden: true });
    const names = Object.keys(tool.validators);
    const line = el("p", { class: `note${tool.progress.error ? " bad" : ""}`, role: "status" }, tool.progress.error
      || (tool.own ? `Este pregătit: ${names.length} declarații. Versiunile au fost căutate la ANAF pe ${tool.looked}.` : tool.folder ? "Se folosește cel din dosarul de mai jos." : "Nu este pregătit încă."));
    const follow = async () => {
      ready.disabled = true;
      bar.hidden = false;
      line.classList.remove("bad");
      const state = await followTool(bar, line);
      if (state) await open("maintenance");
      if (state && !state.progress.error) say("DUKIntegrator este pregătit. Declarațiile se verifică de acum la „Generare XML”");
    };
    const ready = button(tool.own ? "Caut versiuni noi" : "Pregătesc DUKIntegrator", async () => {
      await api("POST", "/api/maintenance/anaf-tool/prepare", {});
      await follow();
    }, { class: "main" });
    // It goes on when this page is left, and is shown again here.
    if (tool.progress.running) setTimeout(() => follow().catch((error) => say(error.message, true)));
    const places = el("datalist", { id: "duk-places" }, ...tool.found.map((folder) => el("option", { value: folder })));
    const toolForm = el("form", { class: "form" }, field("Dosarul DUKIntegrator instalat de dvs.", "folder", tool.own ? "" : tool.folder ?? tool.found[0] ?? "", { list: "duk-places" }), places);
    toolForm.append(el("div", { class: "bar" }, button("Salvez dosarul", async () => {
      const wanted = values(toolForm);
      if (tool.own && !wanted.folder.trim() && !(await ask("Dosarul este gol. Renunțați la DUKIntegrator? Fișierele lui se șterg și declarațiile nu se mai verifică."))) return;
      const kept = await api("PUT", "/api/maintenance/anaf-tool", wanted);
      delete toolForm.dataset.dirty;
      await open("maintenance");
      say(kept.folder ? "Declarațiile se verifică de acum cu DUKIntegrator" : "Declarațiile nu se mai verifică cu DUKIntegrator");
    })));
    const rates = await rateSourceBar(() => open("maintenance"));
    return [el("p", { class: "note" }, "Aceste preferințe se rețin pe acest calculator."), form,
      el("h2", {}, "Verificarea declarațiilor și fișierele PDF (pentru toate societățile)"),
      el("p", { class: "note" }, "DUKIntegrator este programul gratuit al ANAF. LibreConta îl aduce de la ANAF, împreună cu un Java numai pentru el, cam 80 MB. Atunci „Generare XML” verifică declarația și deschide fereastra de semnare, iar „Generare PDF” face formularul oficial. La o verificare, cel mult o dată pe zi, se caută versiuni noi la ANAF. Declarațiile nu pleacă de pe calculator."),
      line, bar, el("form", { class: "form" }, el("div", { class: "bar" }, ready)),
      el("p", { class: "note" }, "Dacă l-ați instalat dvs. și aveți Java, puteți alege dosarul lui:"), toolForm,
      el("h2", {}, "Preluare curs valutar (pentru societatea curentă)"), rates.nodes];
  },

  async company() {
    const firms = await call("GET", "");
    const form = el("form", { class: "form" }, field("Denumirea copiei", "name", `${app.firm.name} - copie`, { required: true }));
    form.append(el("div", { class: "bar" }, button("Copiază societatea", async () => {
      const made = await api("POST", base("copy"), { name: values(form).name });
      say(`A fost creată societatea ${made.code} ${made.name}`);
    }, { class: "saves" })));
    return [
      el("h2", {}, "Copiere"), form,
      el("h2", {}, "Ștergere"),
      el("p", { class: "note" }, "Societatea dispare din listă. Folderul ei se mută în „sterse”, iar înainte se face o salvare."),
      el("div", { class: "bar" }, button("Șterge societatea curentă", async () => {
        await api("POST", base("delete"), {});
        app.firm = app.closing = app.start = null;
        await open("firms");
        say(`Societatea a fost ștearsă. Au rămas ${firms.length - 1}`);
        location.reload();
      })),
    ];
  },
};

async function maintenance(root) {
  const tab = app.maintenanceTab ?? "backup";
  const content = await panes[tab]();
  show(root, "Întreținerea bazei de date",
    el("div", { class: "bar" }, ...tabs.map(([key, label]) => button(label, async () => {
      app.maintenanceTab = key;
      await open("maintenance");
    }, { "aria-pressed": String(key === tab) }))),
    el("p", { class: "note" }, `Societatea curentă: ${app.firm.code} ${app.firm.name}`),
    ...content);
}

/** Proposes a backup of the chosen company when its data is well ahead of the last one. */
export const proposeBackup = guarded(async () => {
  const days = Number(app.options?.backup_days ?? 10);
  if (!app.user?.admin || days >= 99) return;
  if (!(await api("GET", base(`due?days=${days}`)))) return;
  if (await ask(`Au trecut peste ${days} zile de date de la ultima salvare. Salvați datele acum?`, true)) {
    const [made] = await api("POST", "/api/maintenance/backup", { code: app.firm.code });
    say(`Salvat: ${made.archive.name}`);
  }
});

export const maintenanceScreens = { maintenance };
