// The programs and the assistants outside: their keys ("Acces API", "Asistenți AI"), the addresses
// for messages, and the list "De aprobat", where a person decides about what an assistant asked.
import { api } from "./auth.js";
import { toCopy } from "./server.js";
import { app, ask, button, call, check, choice, el, field, grid, hooks, localTime, money, monthTitle, open, refresh, roDate, say, show, text, values, wrong } from "./ui.js";

const rights = [["add", "Adaugă"], ["modify", "Modifică"], ["delete", "Șterge"], ["validate", "Validează"], ["devalidate", "Devalidează"], ["pay", "Încasează / plătește"], ["mail", "Trimite e-mail"]];
const names = (key) => rights.filter(([k]) => key.rights[k]).map(([, label]) => label.toLowerCase()).join(", ") || "numai citește";
const state = (key) => (key.stopped ? "oprită" : key.until && key.until < new Date().toISOString().slice(0, 10) ? "expirată" : "pornită");

/** The table of keys of one kind, with the form for a new one or for a change. */
async function keysOf(kind, holder, made) {
  const [{ keys, users }, firms] = await Promise.all([api("GET", "/api/automation/keys"), call("GET", "")]);
  const own = keys.filter((k) => k.kind === kind);
  const assistant = kind === "assistant";
  let chosen = null;
  const place = el("div");
  const again = () => keysOf(kind, holder, made);
  const edit = (key) => {
    // Every company, also a later one, is asked for by name; else the ticked ones, at first the open one.
    const every = Boolean(key.id) && !key.companies.length;
    const scope = (value, words, checked) => el("label", { class: "check wide" }, el("input", { type: "radio", name: "scope", value, checked }), words);
    const ticks = firms.map((f) => el("input", { type: "checkbox", "data-company": f.code, checked: key.id ? key.companies.includes(f.code) : f.code === app.firm?.code }));
    // Said in the group itself: a bubble over a box would cover the other choice.
    const none = el("p", { class: "bad wide", role: "alert" });
    const form = el("form", { class: "form" },
      field(assistant ? "Nume (de exemplu Claude Ana)" : "Numele programului care o folosește", "name", key.name ?? "", { required: true }),
      choice("Lucrează în numele", "user", users.map((u) => [String(u.id), u.name]), String(key.user ?? app.user.id)),
      field("Bună până la (gol: fără sfârșit)", "until", key.until ?? "", { type: "date" }),
      field("Cereri pe minut", "per_minute", key.per_minute ?? 120, { type: "number", min: 1, max: 100000 }),
      el("fieldset", {}, el("legend", {}, "Societăți"), scope("some", "Numai societățile bifate", !every),
        ...firms.map((f, at) => el("label", { class: "check" }, ticks[at], `${f.code} ${f.name}`)),
        scope("all", "Toate societățile, și cele viitoare", every), none),
      el("fieldset", {}, el("legend", {}, assistant ? "Ce poate cere, pe lângă citire" : "Ce poate face, pe lângă citire"), ...rights.map(([k, label]) => check(label, k, key.rights?.[k] ?? false)),
        el("p", { class: "note wide" }, `Nimic bifat: ${assistant ? "asistentul" : "programul"} numai citește.`)),
      el("fieldset", {}, el("legend", {}, "Date personale"), check("Vede salarii, CNP și conturi bancare de persoane", "personal", key.personal ?? false),
        el("p", { class: "note wide" }, "Fără această bifă, CNP, IBAN, actul de identitate și sumele salariilor apar ca [ascuns]. Registrele contabile se citesc și fără ea: acolo sunt totalurile salariilor, iar în explicații pot fi nume de salariați.")));
    const everyCompany = () => form.querySelector("[name=scope]:checked").value === "all";
    const narrow = () => {
      for (const tick of ticks) tick.disabled = everyCompany();
      none.textContent = "";
    };
    form.addEventListener("change", narrow);
    narrow();
    if (assistant) form.append(el("p", { class: "note wide" }, "Documentele adăugate de asistent rămân nevalidate. Validarea, ștergerea, articolele contabile, plățile, e-mailul, trimiterea la ANAF, setările, prețurile de vânzare și conturile bancare nu se fac niciodată direct: așteaptă în „De aprobat” hotărârea unei persoane."));
    form.append(el("div", { class: "bar" }, button("_Salvez", async () => {
      const v = values(form);
      if (!v.name) throw wrong(form.querySelector("[name=name]"), "Dați-i un nume, ca să o recunoașteți");
      // The server takes an empty list as every company: it is sent only when that was chosen.
      const companies = everyCompany() ? [] : ticks.filter((tick) => tick.checked).map((tick) => tick.dataset.company);
      if (!everyCompany() && !companies.length) {
        none.textContent = "Bifați cel puțin o societate sau alegeți „Toate societățile, și cele viitoare”.";
        return ticks[0]?.focus();
      }
      const body = { name: v.name, kind, user: Number(v.user), companies,
        rights: Object.fromEntries(rights.map(([k]) => [k, v[k]])), personal: v.personal, per_minute: Number(v.per_minute) || 120, until: v.until || null };
      if (key.id) {
        await api("PUT", `/api/automation/keys/${key.id}`, body);
        await again();
        say(`Cheia „${v.name}” a fost salvată`);
      } else {
        const { secret } = await api("POST", "/api/automation/keys", body);
        await again();
        await made(secret, v.name);
      }
    }, { class: "main" }), button("_Renunț", () => place.replaceChildren())));
    if (key.id) form.querySelector("[name=user]").disabled = true;
    place.replaceChildren(form);
    form.querySelector("[name=name]").focus();
  };
  const one = (work) => () => (chosen ? work(chosen) : say("Alegeți întâi un rând din tabel", true));
  // What works with a chosen key is grey until there is one.
  const picked = [button("_Modific", one(edit), { disabled: true }),
      button("O_presc / pornesc", one(async (key) => {
        await api("PUT", `/api/automation/keys/${key.id}/stopped`, { stopped: !key.stopped });
        await again();
        say(key.stopped ? `Cheia „${key.name}” merge din nou` : `Cheia „${key.name}” a fost oprită. De acum nu mai deschide nimic`);
      }), { disabled: true }),
      button("Ș_terg", one(async (key) => {
        if (!(await ask(`Ștergeți cheia „${key.name}”? Programul care o folosește nu mai intră. Nu se poate da înapoi.`))) return;
        await api("DELETE", `/api/automation/keys/${key.id}`);
        await again();
      }), { disabled: true })];
  holder.replaceChildren(
    el("div", { class: "bar" }, button(assistant ? "_Adaug un asistent" : "_Adaug o cheie", () => edit({})), ...picked),
    place,
    own.length ? grid([text("Nume", "name"), { title: "Cheia", show: (k) => `${k.hint}…` }, { title: "În numele", show: (k) => users.find((u) => u.id === k.user)?.name ?? "șters" },
      { title: "Societăți", show: (k) => k.companies.join(", ") || "toate" }, { title: "Poate", show: names }, { title: "Date personale", show: (k) => (k.personal ? "da" : "nu") },
      { title: "Până la", show: (k) => (k.until ? roDate(k.until) : "") }, { title: "Stare", show: state }, { title: "Folosită", show: (k) => (k.last_used ? localTime(k.last_used) : "niciodată") }],
    own, { onselect: (key) => { chosen = key; for (const node of picked) node.disabled = false; }, rowClass: (k) => (state(k) === "pornită" ? "" : "gone") })
      : el("p", { class: "empty" }, assistant ? "Niciun asistent nu are acces." : "Niciun program nu are acces."));
}

/** The address of a program that wants to hear when something happens. */
async function hooksOf(holder) {
  const [{ webhooks, events }, firms] = await Promise.all([api("GET", "/api/automation/webhooks"), call("GET", "")]);
  let chosen = null;
  const place = el("div");
  const label = new Map(events);
  const again = () => hooksOf(holder);
  const edit = (hook) => {
    const form = el("form", { class: "form" }, field("Nume", "name", hook.name ?? ""), field("Adresa", "url", hook.url ?? "", { placeholder: "ex. https://magazin.ro/mesaje", required: true }),
      choice("Societatea", "company", firms.map((f) => [f.code, `${f.code} ${f.name}`]), hook.company ?? app.firm?.code),
      el("fieldset", {}, el("legend", {}, "Când trimite"), ...events.map(([key, words]) => check(words, key, hook.events?.includes(key) ?? false))));
    form.append(el("div", { class: "bar" }, button("_Salvez", async () => {
      const v = values(form);
      if (!v.url) throw wrong(form.querySelector("[name=url]"), "Scrieți adresa la care ascultă celălalt program");
      const chosen_ = events.map(([key]) => key).filter((key) => v[key]);
      if (!chosen_.length) throw new Error("Bifați cel puțin un eveniment");
      const { secret } = await api(hook.id ? "PUT" : "POST", hook.id ? `/api/automation/webhooks/${hook.id}` : "/api/automation/webhooks", { name: v.name, url: v.url, company: v.company, events: chosen_ });
      await again();
      if (secret) await onceShown(`Secretul adresei ${v.url}`, "Cu el, celălalt program verifică semnătura mesajelor, după Standard Webhooks. Dacă se pierde, ștergeți adresa și adăugați-o din nou.", secret);
      say("Adresa a fost salvată. Mesajele pleacă pentru ce se întâmplă de acum");
    }, { class: "main" }), button("_Renunț", () => place.replaceChildren())));
    place.replaceChildren(form);
    form.querySelector("input").focus();
  };
  const sent = async (hook) => {
    const list = await api("GET", `/api/automation/webhooks/${hook.id}/deliveries`);
    let one = null;
    place.replaceChildren(el("h3", {}, `Mesaje către ${hook.url}`),
      list.length ? grid([{ title: "Când", show: (d) => localTime(d.made) }, { title: "Ce", show: (d) => label.get(d.event) ?? d.event }, { title: "Stare", show: (d) => ({ waiting: "așteaptă", delivered: "ajuns", failed: "nu a ajuns" })[d.state] },
        { title: "Încercări", show: (d) => d.attempts }, { title: "Ultimul răspuns", show: (d) => d.answer }], list, { onselect: (d) => { one = d; }, aside: true }) : el("p", { class: "empty" }, "Niciun mesaj încă."),
      el("div", { class: "bar" }, button("Trimit un mesaj de probă", async () => {
        await api("POST", `/api/automation/webhooks/${hook.id}/test`, {});
        await sent(hook);
        say("Mesajul de probă pleacă în câteva secunde");
      }), button("Trimit din nou mesajul ales", async () => {
        if (!one) throw new Error("Alegeți întâi un mesaj");
        await api("POST", `/api/automation/deliveries/${one.id}/again`, {});
        await sent(hook);
      }), button("Reîncarc", () => sent(hook)), button("Închid", () => place.replaceChildren())));
  };
  const one = (work) => () => (chosen ? work(chosen) : say("Alegeți întâi un rând din tabel", true));
  const picked = [button("Modific adresa", one(edit), { disabled: true }), button("Mesaje trimise", one(sent), { disabled: true }),
    button("Opresc / pornesc mesajele", one(async (hook) => {
      await api("PUT", `/api/automation/webhooks/${hook.id}/stopped`, { stopped: !hook.stopped });
      await again();
    }), { disabled: true }),
    button("Șterg adresa", one(async (hook) => {
      if (!(await ask(`Nu mai trimiteți mesaje la ${hook.url}?`))) return;
      await api("DELETE", `/api/automation/webhooks/${hook.id}`);
      await again();
    }), { disabled: true })];
  holder.replaceChildren(el("div", { class: "bar" }, button("Adaug o adresă", () => edit({})), ...picked), place,
  webhooks.length ? grid([text("Nume", "name"), text("Adresa", "url"), text("Societatea", "company"), { title: "Când", show: (h) => h.events.map((e) => label.get(e) ?? e).join("; ") },
    { title: "Stare", show: (h) => (h.stopped ? "oprită" : h.failed ? `${h.failed} mesaje nu au ajuns` : "pornită") }], webhooks, { onselect: (hook) => { chosen = hook; for (const node of picked) node.disabled = false; }, rowClass: (h) => (h.stopped ? "gone" : "") })
    : el("p", { class: "empty" }, "Niciun program nu așteaptă mesaje."));
}

const shownOnce = (secret, name, ...more) => onceShown(`Cheia „${name}”`, "Cine o are poate face ce poate cheia. Dacă ajunge unde nu trebuie, opriți-o din tabel.", secret, ...more);
const onceShown = (title, words, secret, ...more) => new Promise((resolve) => {
  const dialog = el("dialog", { class: "secret-key" }, el("h2", {}, title), el("p", {}, el("strong", {}, "Copiați acum textul: nu se mai arată niciodată. "), words), toCopy(secret), ...more,
    el("div", { class: "bar" }, button("Am copiat-o", () => { dialog.close(); dialog.remove(); resolve(); }, { class: "main" })));
  dialog.addEventListener("cancel", (event) => event.preventDefault());
  document.body.append(dialog);
  dialog.showModal();
});

const UNPROTECTED = "dar atunci cheia circulă neprotejată: mai bine porniți HTTPS (Administrare, Întreținere BD, Client-Server). Din internet merge numai cu HTTPS.";

/** The address of a program on another computer while the office is served without HTTPS. */
const inOffice = (address, path) => (address?.startsWith("http://")
  ? el("p", { class: "note" }, "De pe alt calculator din rețeaua firmei: ", el("strong", {}, `${address}${path}`), `. Merge și fără HTTPS, ${UNPROTECTED}`)
  : "");

async function apiAccess(root) {
  const [keys, messages] = [el("div"), el("div")];
  const { address } = await api("GET", "/api/automation/places");
  await keysOf("program", keys, (secret, name) => shownOnce(secret, name, el("p", {}, "O probă, din linia de comandă:"), toCopy(`curl ${location.origin}/api/v1/companies -H 'Authorization: Bearer ${secret}'`)));
  await hooksOf(messages);
  show(root, "Acces API", el("p", { class: "note" }, "Un magazin online, un ERP sau un script lucrează cu LibreConta prin API: tot ce faceți pe ecrane, cu aceleași reguli și drepturi. Ce ține de Configurare (utilizatori, chei, rețea, restaurare, ANAF) nu se deschide cu nicio cheie. ",
    el("a", { href: "/api/v1/docs", target: "_blank" }, "Descrierea API-ului și exemple")), inOffice(address, "/api/v1"), el("h2", {}, "Chei"), keys, el("h2", {}, "Mesaje către alte programe"), messages);
}

/** The lines to copy for one assistant, for this computer and for a server. */
function linesFor({ program, data, address }, secret) {
  const windows = program.includes("\\");
  const json = (value) => JSON.stringify(value, null, 2);
  const quoted = (value) => (windows ? `"${value}"` : `'${value.replaceAll("'", "'\\''")}'`);
  const toml = (value) => JSON.stringify(value);
  const local = { command: program, args: ["--mcp", "--data", data], env: { LIBRECONTA_KEY: secret } };
  const near = [["Claude Code", `claude mcp add libreconta --env LIBRECONTA_KEY=${secret} -- ${quoted(program)} --mcp --data ${quoted(data)}`],
    ["Claude Desktop, în claude_desktop_config.json", json({ mcpServers: { libreconta: local } })],
    ["Codex, în ~/.codex/config.toml", `[mcp_servers.libreconta]\ncommand = ${toml(program)}\nargs = ["--mcp", "--data", ${toml(data)}]\nenv = { LIBRECONTA_KEY = ${toml(secret)} }`]];
  const far = address ? [["Claude Code", `claude mcp add --transport http libreconta ${address}/mcp --header "Authorization: Bearer ${secret}"`],
    ["Codex, în ~/.codex/config.toml (cheia stă în variabila LIBRECONTA_KEY)", `[mcp_servers.libreconta]\nurl = ${toml(`${address}/mcp`)}\nbearer_token_env_var = "LIBRECONTA_KEY"`],
    ["Alt asistent care știe MCP", `${address}/mcp\nAuthorization: Bearer ${secret}`]] : [];
  const part = (title, note, list, isOpen) => el("details", { open: isOpen }, el("summary", {}, title), el("p", { class: "note" }, note), ...list.map(([name, lines]) => el("div", {}, el("strong", {}, name), toCopy(lines, lines.split("\n").length))));
  return [part("Asistentul este pe acest calculator", "LibreConta trebuie să fie pornit cât lucrează asistentul.", near, true),
    far.length ? part("Asistentul este pe alt calculator", address.startsWith("https://") ? "Prin internet sau prin rețea. Din internet merge numai cu HTTPS." : `În rețeaua firmei merge și fără HTTPS, ${UNPROTECTED}`, far, false)
      : el("p", { class: "note" }, "Pentru un asistent de pe alt calculator, deschideți întâi programul pentru rețea: Administrare, Întreținere BD, Client-Server. Din internet merge numai cu HTTPS.")];
}

async function assistants(root) {
  const keys = el("div");
  const places = await api("GET", "/api/automation/places");
  await keysOf("assistant", keys, (secret, name) => shownOnce(secret, name, ...linesFor(places, secret)));
  show(root, "Asistenți AI", el("p", { class: "note" }, "Un asistent ca Claude sau Codex citește contabilitatea și pregătește documente: „cine nu a plătit?”, „pune factura din acest PDF”, „de ce nu se leagă contul 4426?”. Ce citește asistentul ajunge la firma care îl face (Anthropic, OpenAI și altele). Fiecare asistent are cheia lui, iar pașii lui se văd în Jurnal operare."),
    inOffice(places.address, "/mcp"), keys, el("h2", {}, "Cum îl legați"), el("ol", { class: "note" }, el("li", {}, "Adăugați un asistent aici. La început numai citește; bifați ce mai poate cere."), el("li", {}, "Copiați rândurile pentru programul dumneavoastră: apar o singură dată, împreună cu cheia."), el("li", {}, "Întrebați-l: „Ce societăți sunt în LibreConta?”")),
    el("details", {}, el("summary", {}, "Rândurile de copiat, fără cheie"), ...linesFor(places, "CHEIA-DUMNEAVOASTRĂ")));
}

/** A request of an assistant in the words of a person, with what it sends. */
const readable = (value, deep = 0) => {
  if (value === null || typeof value !== "object") return el("span", {}, String(value ?? ""));
  const pairs = Array.isArray(value) ? value.map((v, at) => [String(at + 1), v]) : Object.entries(value);
  return el("dl", { class: "sent" }, ...pairs.filter(([, v]) => v !== null && v !== "").slice(0, 200).flatMap(([name, v]) => [el("dt", {}, name), el("dd", {}, deep > 5 ? JSON.stringify(v) : readable(v, deep + 1))]));
};
/** The names of what a request sends, as the screens call them. */
const sentAs = { account: "Cont", amount: "Suma", date: "Data", due: "Scadent", number: "Număr document", debit: "Cont debit", credit: "Cont credit", explanation: "Explicație",
  document: "Document", month: "Luna", name: "Denumire", notes: "Informații", rate: "Curs" };
const inWords = (value) => {
  if (typeof value === "boolean") return value ? "da" : "nu";
  const text = String(value);
  if (/^\d{4}-\d{2}-\d{2}$/.test(text)) return roDate(text);
  if (/^\d{4}-\d{2}$/.test(text)) return monthTitle(text);
  return /^-?\d+\.\d{2}$/.test(text) ? money(text) : text;
};

/** What a short request will do, field by field, so that nobody approves an amount or an account
 * that is not in sight. Null when the request has a part that these words do not cover: then all
 * of it is opened instead. */
function facts(asked) {
  if (!asked.body || typeof asked.body !== "object" || Array.isArray(asked.body)) return null;
  // The documents are named above.
  const sent = Object.entries(asked.body).filter(([key, value]) => key !== "ids" && value !== null && value !== "");
  if (!sent.every(([key, value]) => sentAs[key] && typeof value !== "object")) return null;
  const labels = { ...sentAs };
  if (/\/payment(\?|$)/.test(asked.path)) {
    const collects = asked.about?.[0]?.startsWith("Ieșire");
    Object.assign(labels, { amount: collects ? "Suma de încasat" : "Suma de plătit", account: collects ? "În contul" : "Din contul", date: collects ? "Data încasării" : "Data plății" });
  }
  const order = Object.keys(sentAs);
  sent.sort(([a], [b]) => (a === "amount" ? -1 : b === "amount" ? 1 : order.indexOf(a) - order.indexOf(b)));
  return sent.length ? [el("dl", { class: "sent facts" }, ...sent.flatMap(([key, value]) => [el("dt", {}, labels[key]), el("dd", {}, inWords(value))]))] : [];
}

const decided = { approved: "aprobată", refused: "refuzată", failed: "nu a reușit", waiting: "așteaptă", working: "se face" };

async function approvals(root) {
  const [{ waiting, decided: done }, firms] = await Promise.all([api("GET", "/api/approvals"), call("GET", "")]);
  const firm = (code) => `${code} ${firms.find((f) => f.code === code)?.name ?? ""}`.trim();
  const card = (asked) => {
    const seen = facts(asked);
    const node = el("article", { class: "asked" }, el("header", {}, el("strong", {}, asked.summary), el("span", { class: "note" }, `${asked.key_name || "asistent șters"}, societatea ${firm(asked.company)}, ${localTime(asked.made)}`)),
      asked.about?.length ? el("ul", {}, ...asked.about.map((line) => el("li", {}, line))) : null,
      ...(seen ?? []),
      asked.why ? el("p", {}, "Asistentul spune: ", el("q", {}, asked.why)) : null,
      el("details", { open: !seen && asked.body !== null }, el("summary", {}, "Ce trimite exact"), el("p", { class: "note" }, `${asked.method} ${asked.path}`), asked.body === null ? el("p", {}, "Nimic în plus") : readable(asked.body)),
      el("div", { class: "bar" }, button("Aprob", async () => {
        await api("POST", `/api/approvals/${asked.id}`, { seen: asked.seen });
        await open("approvals");
        await refresh();
        say(`S-a făcut: ${asked.summary}`);
      }, { class: "main" }), button("Refuz", async () => {
        await api("DELETE", `/api/approvals/${asked.id}`);
        await open("approvals");
        await refresh();
        say("Cererea a fost refuzată. Nu s-a schimbat nimic");
      })));
    return node;
  };
  show(root, "De aprobat", el("p", { class: "note" }, "Ce au cerut asistenții și nu au voie să facă singuri. Până la „Aprob” nu s-a schimbat nimic. Aprobarea face operația în numele dumneavoastră, cu drepturile dumneavoastră."),
    waiting.length ? el("div", { class: "form asked-list" }, ...waiting.map(card)) : el("p", { class: "empty" }, "Nu așteaptă nimic."),
    done.length ? el("h2", {}, "Hotărâte") : "", done.length ? grid([{ title: "Când", show: (a) => (a.decided ? localTime(a.decided) : "") }, text("Operația", "summary"), text("Asistentul", "key_name"), { title: "Societatea", show: (a) => firm(a.company) },
      { title: "Cum", show: (a) => decided[a.state] }, text("De cine", "by"), { title: "Ce a spus programul", show: (a) => (a.state === "failed" ? a.answer?.error ?? "" : "") }], done, { aside: true }) : "");
}

hooks.waiting = () => api("GET", "/api/approvals/waiting");

export const automationScreens = { apiAccess, assistants, approvals };
