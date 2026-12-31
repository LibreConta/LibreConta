// E-mail through the SMTP server of "Întreținere BD": its page, the sending windows and the
// progress of a sending to many partners. Without a server the other modules make drafts.
// printing.js and this module use each other's functions, so nothing here runs on loading.
import { api } from "./auth.js";
import { panel } from "./common.js";
import { formats } from "./export.js";
import { table } from "./panel.js";
import { base64, fileName } from "./printing.js";
import { app, ask, book, button, call, check, el, field, open, refused, say, until, values } from "./ui.js";

/** Whether the company sends through a server, and from which address. */
export const mailState = async () => (app.firm && !app.firm.blocked ? book("GET", "/mail") : { smtp: false, report: false });

/** The page "Mail" of the maintenance, for the chosen company. */
export async function mailPane() {
  const path = (rest = "") => `/api/maintenance/${app.firm.code}/mail${rest}`;
  const saved = await api("GET", path());
  const form = el("form", { class: "form" },
    field("Server de mail", "server", saved.server, { maxlength: 253 }),
    field("Adresa de mail", "address", saved.address, { type: "email", maxlength: 254 }),
    field("Parola", "password", "", { type: "password", autocomplete: "new-password", maxlength: 200,
      placeholder: saved.has_password ? "păstrată dacă serverul, portul și adresa rămân" : "" }),
    field("Port SMTP", "port", saved.port || "587", { inputmode: "numeric" }),
    check("SSL", "ssl", saved.configured ? saved.ssl : true));
  const state = el("p", { class: "note", role: "status" });
  form.addEventListener("submit", (e) => e.preventDefault());
  form.append(el("div", { class: "bar" },
    button("_Test", async () => {
      const v = values(form);
      state.textContent = "Se trimite mesajul de probă...";
      try {
        await api("POST", path("/test"), { ...v, port: Number(v.port) });
      } finally {
        state.textContent = "";
      }
      await open("maintenance");
      say("Mesajul de probă a fost primit de server, iar setările au fost salvate");
    }, { class: "main" }),
    ...(saved.configured ? [
      button("Aplică aceleași setări pentru toate firmele din program", async () => {
        const { companies } = await api("POST", path("/everywhere"), {});
        say(`Setările au fost aplicate la ${companies} societăți`);
      }),
      button("Șterg setările", async () => {
        if (!(await ask("Ștergeți setările serverului de mail? Mesajele vor fi din nou ciorne."))) return;
        await api("DELETE", path());
        await open("maintenance");
        say("Setările de mail au fost șterse");
      }),
    ] : [])));
  return [
    el("p", { class: "note" }, "Cu un server configurat, mesajele pleacă direct din program; fără, se pregătesc ciorne pentru programul de e-mail. „Test” trimite un mesaj la adresa de mail de mai jos, iar setările se salvează numai dacă testul reușește."),
    el("p", { class: "note" }, "Portul 465 folosește TLS de la început; celelalte porturi cer STARTTLS. La Gmail și Yahoo se folosește o parolă de aplicație."),
    form,
    state,
  ];
}

/** The content as the recipient gets it: without the hints of the screen, such as notes. */
function outgoing(content) {
  const copy = content.cloneNode(true);
  for (const node of copy.querySelectorAll("[title]")) node.removeAttribute("title");
  return copy.innerHTML;
}

/** The window of a printed document or report: it goes attached as a page. */
export function sendWindow(title, content, data) {
  const form = el("form", { class: "form" },
    field("Către", "to", app.mailTo ?? "", { placeholder: "ex. nume@exemplu.ro; altul@exemplu.ro" }),
    field("Subiect", "subject", `${title} - ${app.firm.name}`, { maxlength: 200 }),
    field("Mesaj", "text", "Vă trimit atașat situația."),
    data ? check("Atașez și tabelul în Excel", "excel", false) : null);
  form.addEventListener("submit", (e) => e.preventDefault());
  const dialog = panel("Trimitere pe e-mail",
    el("p", { class: "note" }, "Mesajul pleacă prin serverul de mail al societății, cu pagina tipărită atașată (HTML)."),
    form,
    el("div", { class: "bar" },
      button("Trimit", async () => {
        const v = values(form);
        const files = [{ name: `${fileName(title)}.html`, html: outgoing(content) }];
        if (v.excel) files.push({ name: `${fileName(title)}.xlsx`, base64: await base64(formats.xlsx[1](data)) });
        const { to } = await book("POST", "/mail/report", { to: v.to, subject: v.subject, text: v.text, document: title, files });
        dialog.close();
        say(`Mesaj trimis către ${to.join(", ")}`);
      }, { class: "main" }),
      button("Închid", () => dialog.close())));
}

export async function sendInvoice(id, sheet) {
  const { to } = await book("POST", `/documents/${id}/mail`, { html: outgoing(sheet) });
  say(`Factura a fost trimisă către ${to.join(", ")}`);
}

export async function sendPayslip(payroll, employee) {
  const { to } = await book("POST", `/payrolls/${payroll}/lines/${employee}/send`, {});
  say(`Fluturașul a fost trimis către ${to.join(", ")}`);
}

/** One message for each partner, then the progress with the result of each. */
export async function sendStatements(direction, messages, currency) {
  const code = app.firm.code;
  // The program makes each page from its own books.
  const { job, without } = await book("POST", `/mail/statements/${direction}`,
    { to: until(), ...(currency && { currency }), messages: messages.map((m) => ({ partner: m.partner })) });
  const bar = el("progress", { "aria-label": "Mesaje trimise" });
  const status = el("p", { role: "status" });
  const results = el("div");
  const stop = button("_Opresc trimiterea", () => call("DELETE", `/${code}/mail/jobs/${job}`));
  const dialog = panel("Trimitere pe e-mail", bar, status, results,
    without.length ? el("p", { class: "note" }, `Fără adresă de e-mail, nu au primit mesaj: ${without.join(", ")}`) : null,
    el("p", { class: "note" }, "Trimiterea continuă și dacă închideți fereastra. Rezultatul rămâne în Jurnalul de operare."),
    el("div", { class: "bar" }, stop, button("Închid", () => dialog.close(), { class: "main" })));
  // Not `guarded`: it would clear the message line at every look.
  const look = async () => {
    try {
      const progress = await call("GET", `/${code}/mail/jobs/${job}`);
      const sent = progress.results.filter((r) => r.sent).length;
      bar.max = progress.total;
      bar.value = progress.results.length;
      const done = progress.stopped ? "Oprit" : "Gata";
      status.textContent = progress.finished ? `${done}: ${sent} din ${progress.total} mesaje trimise` : `Se trimit mesajele: ${progress.results.length} din ${progress.total}`;
      stop.disabled = progress.finished;
      results.replaceChildren(table(["Terț", "Adresă", "Rezultat"], progress.results.map((r) => [r.name, r.to, r.sent ? "trimis" : r.error])));
      if (!progress.finished && dialog.isConnected) setTimeout(look, 500);
    } catch (error) {
      if (error !== refused) say(error.message, true);
    }
  };
  await look();
}
