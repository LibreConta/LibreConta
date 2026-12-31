// Login, the first start, the own password, the users with their rights and the logs.
import { preferences } from "./general.js";
import { printSheet, table as table_ } from "./panel.js";
import { inWindow, logo, tell, themeSwitch } from "./shell.js";
import { ownAccount } from "./account.js";
import { proposeBackup } from "./maintenance.js";
import { $, actions, agree, app, ask, book, button, call, check, choice, el, field, grid, guarded, hooks, keepProof, localTime, menu, roDate, open, query, quickSearch, say, send, show, text, values, wrong, monthTitle, newLine, must } from "./ui.js";

/** A request outside one company. A `Blob` body goes out as it is. */
export async function api(method, path, body, agreed = []) {
  const raw = body instanceof Blob;
  const response = await send(path, {
    method,
    headers: { ...(body === undefined ? {} : { "Content-Type": raw ? "application/octet-stream" : "application/json" }), ...(agreed.length ? { Confirmed: agreed.join() } : {}) },
    body: body === undefined || raw ? body : JSON.stringify(body),
  });
  const data = await response.json().catch(() => null);
  if (response.status === 401 && data?.login) {
    await renew();
    return api(method, path, body, agreed);
  }
  if (response.status === 409 && data?.question) return api(method, path, body, await agree(data, agreed));
  if (!response.ok) throw new Error(data?.error || `Eroare ${response.status}`);
  return data;
}

const password = (label, name, autocomplete = "new-password") => field(label, name, "", { type: "password", autocomplete, required: true });
const twice = (v) => {
  if (v.password !== v.repeat) throw new Error("Parola nouă și repetarea ei nu coincid");
  return v.password;
};
const RULE = "Cel puțin 8 caractere, nu numai cifre.";

/** A new password and its repetition, side by side, with the rule and a tick that shows them. */
function secretPair(title, label = "Parolă") {
  const hidden = (text, name) => field(text, name, "", { type: "password", autocomplete: "new-password" });
  const pair = el("fieldset", { class: "secret" }, el("legend", {}, title), hidden(label, "password"), hidden("Repetă parola", "repeat"),
    el("label", { class: "check" }, el("input", { type: "checkbox", onchange: (e) => {
      for (const input of pair.querySelectorAll("[name]")) input.type = e.target.checked ? "text" : "password";
    } }), "Arată parola"), el("span", { class: "note" }, RULE));
  return pair;
}
/** What was typed in the pair, checked field by field; nothing typed gives `null`. */
function typedPair(form) {
  const [password, repeat] = ["password", "repeat"].map((name) => form.querySelector(`[name=${name}]`));
  if (!password || !password.value && !repeat.value) return null;
  if (password.value.length < 8) throw wrong(password, "Parola are cel puțin 8 caractere");
  if (/^\d+$/.test(password.value)) throw wrong(password, "Parola are și litere sau semne, nu numai cifre");
  if (!repeat.value) throw wrong(repeat, "Repetați parola");
  if (repeat.value !== password.value) throw wrong(repeat, "Nu este aceeași parolă");
  return password.value;
}

// Tells this browser from strangers, whose wrong passwords then do not delay it.
const DEVICE = "libreconta-device";

/** A login or first-start form in a dialog of its own, over whatever is being edited. */
function credentials(setup) {
  return new Promise((resolve) => {
    // Shown only when the server says that this user has a second step.
    const phone = el("div", { hidden: true }, field("Codul de pe telefon", "second", "", { inputmode: "numeric", autocomplete: "one-time-code" }),
      el("p", { class: "note" }, "Fără telefon, scrieți unul dintre codurile de rezervă."));
    const form = el("form", { class: "login" },
      logo(), themeSwitch(),
      el("h1", {}, setup ? "Prima pornire" : "Autentificare"),
      setup ? el("p", { class: "note" }, "Alegeți parola utilizatorului ADMIN, de cel puțin 8 caractere, nu numai cifre. Codul de pornire apare în fereastra în care a pornit programul.") : null,
      setup ? field("Cod de pornire", "code", new URLSearchParams(location.hash.slice(1)).get("cod") ?? "", { autocomplete: "off", required: true }) : null,
      field("Utilizator", "name", setup ? "ADMIN" : app.user?.name ?? "", { readonly: setup, autocomplete: "username", required: true }),
      password("Parola", "password", setup ? "new-password" : "current-password"),
      setup ? password("Repetă parola", "repeat") : phone,
      el("p", { class: "bad", role: "alert" }),
      el("div", { class: "bar" }, el("button", { type: "submit", class: "main" }, setup ? "Setez parola" : "Intru în program")));
    const dialog = el("dialog", { class: "gate", oncancel: (e) => e.preventDefault() }, form);
    form.addEventListener("submit", async (event) => {
      event.preventDefault();
      const v = Object.fromEntries(new FormData(form));
      try {
        const { user, proof, device, second } = setup
          ? await api("POST", "/api/setup", { code: v.code, password: twice(v) })
          : await api("POST", "/api/login", { name: v.name, password: v.password, device: localStorage.getItem(DEVICE), code: v.second });
        if (second) {
          phone.hidden = false;
          form.querySelector("[role=alert]").textContent = "";
          phone.querySelector("input").focus();
          return;
        }
        if (device) localStorage.setItem(DEVICE, device);
        keepProof(proof);
        if (setup) history.replaceState(null, "", "/");
        const other = app.user && app.user.name !== user.name;
        app.user = user;
        dialog.close();
        dialog.remove();
        showUser();
        // Another user must not see what the previous one left on the screen.
        if (other) location.reload();
        resolve();
      } catch (error) {
        form.querySelector("[role=alert]").textContent = error.message;
        (phone.hidden ? form.querySelector("[name=password]") : phone.querySelector("input")).select();
      }
    });
    document.body.append(dialog);
    dialog.showModal();
    form.querySelector(setup ? "[name=password]" : app.user ? "[name=password]" : "[name=name]").focus();
    tell("ready");
  });
}

let renewing = null;
/** Asks for the password again when the session has ended. Requests made meanwhile wait. */
export function renew() {
  renewing ??= credentials(false).finally(() => { renewing = null; });
  return renewing;
}
hooks.renew = renew;

export async function signIn() {
  const state = await api("GET", "/api/session");
  if (!state.user) return credentials(state.setup);
  app.user = state.user;
  showUser();
}

/** Leaving the program: the data are saved when that is due and the user agrees. */
async function leaveProgram() {
  if (document.querySelector(".screen .form[data-dirty]") && !(await ask("Sunt date tastate și nesalvate. Ieșiți fără ele?"))) return;
  // The session ends with the program anyway, and the window must close.
  const gone = (error) => { if (!inWindow) throw error; };
  if (app.firm && preferences().backup_on_exit) await proposeBackup();
  await api("POST", "/api/logout", {}).catch(gone);
  for (const form of document.querySelectorAll(".form[data-dirty]")) delete form.dataset.dirty;
  // A window of its own closes, and the program ends with it. A page of a browser stays.
  if (inWindow) tell("close");
  else if (matchMedia("(display-mode: standalone)").matches) window.close();
  location.reload();
}
actions.leaveProgram = leaveProgram;

function showUser() {
  $("who").replaceChildren(
    el("span", { title: "Utilizator" }, app.user.name),
    button("Contul meu", ownAccount),
    button("Ieșire din cont", async () => {
      if (app.firm && preferences().backup_on_exit) await proposeBackup();
      await api("POST", "/api/logout", {});
      location.reload();
    }));
}

const rights = [["add", "Poate adăuga"], ["modify", "Poate modifica"], ["delete", "Poate șterge"],
  ["validate", "Poate valida"], ["devalidate", "Poate devalida"], ["pay", "Poate încasa / plăti"],
  ["mail", "Poate trimite e-mail"]];
const columns = [["code", "Cod"], ["name", "Utilizator"], ["last_name", "Nume"], ["first_name", "Prenume"], ["identity", "CI (serie și număr)"]];
const kinds = [["admin", "Admin"], ["standard", "Standard"], ["operare", "Operare"], ["vanzare", "Vânzare"], ["oaspete", "Oaspete"], ["agent", "Agent"]];
const limits = [["no_draft_print", "Nu tipărește facturi nevalidate"], ["no_markup", "Nu vede adaosul comercial"],
  ["no_price_change", "Nu modifică prețurile de vânzare"], ["own_only", "Vede numai terții și facturile introduse de el"]];
/** What each type is kept from until the Admin changes it. The server holds the same table. */
const usual = { operare: ["no_draft_print", "no_markup"], vanzare: ["no_draft_print", "no_markup", "no_price_change"], agent: limits.map(([key]) => key) };
const kindOf = (user) => (user.admin ? "admin" : user.kind ?? "standard");

/** The cash, bank and warehouse rights of one user in the chosen company. */
async function scopedRights(user, holder) {
  const code = app.firm.code;
  const warehouses = await call("GET", `/${code}/warehouses`);
  const treasury = app.accounts.filter((a) => app.settings.treasury.some((t) => a.symbol === t || a.symbol.startsWith(`${t}.`)));
  const form = el("form", { class: "form" });
  const list = (legend, name, rows, chosen) => el("fieldset", {}, el("legend", {}, legend),
    ...rows.map(([value, label]) => el("label", { class: "check denied" },
      el("input", { type: "checkbox", "data-list": name, value, checked: (chosen ?? []).includes(`${code}:${value}`) }), label)));
  form.append(
    list("Conturi de casă, bancă și deconturi: fără acces", "accounts", treasury.map((a) => [a.symbol, `${a.symbol} ${a.name}`]), user.denied_accounts),
    list("Gestiuni: fără acces", "warehouses", warehouses.map((w) => [String(w.id), `${w.code} ${w.name}`]), user.denied_warehouses),
    el("div", { class: "bar" },
      button("_Salvez", async () => {
        const merged = (name, old) => [...(old ?? []).filter((entry) => !entry.startsWith(`${code}:`)),
          ...[...form.querySelectorAll(`[data-list="${name}"]:checked`)].map((i) => `${code}:${i.value}`)];
        await api("PUT", `/api/users/${user.id}`, { ...user, has_password: undefined,
          denied_accounts: merged("accounts", user.denied_accounts), denied_warehouses: merged("warehouses", user.denied_warehouses) });
        await open("users");
        say(`Drepturile pe conturi și gestiuni au fost salvate pentru ${user.name}`);
      }, { class: "main" }),
      button("Blochez tot", () => { for (const box of form.querySelectorAll("input[type=checkbox]")) box.checked = true; }),
      button("Permit tot", () => { for (const box of form.querySelectorAll("input[type=checkbox]")) box.checked = false; }),
      button("_Renunț", () => holder.replaceChildren())));
  holder.replaceChildren(el("h2", {}, `Conturi și gestiuni: ${user.name}, societatea ${code}`), form);
}
const flatten = (items) => items.flatMap((item) => (item?.[0] === "group" ? flatten(item[2]) : item ? [item] : []));

async function users(root) {
  root.dataset.later = "Opțiunile de meniu și societățile fără acces se aleg aici, după ce salvați utilizatorul nou.";
  const [{ users: rows, screens: known, second }, firms] = await Promise.all([api("GET", "/api/users"), call("GET", "")]);
  let selected = null;
  const holder = el("div");
  const below = el("div", { class: "user-rights" });
  const labels = new Map(menu.flatMap(([title, items]) => flatten(items).map(([name, label]) => [name, `${title.replace("_", "")}: ${label.replace("_", "")}`])));
  const edit = (user) => {
    const form = el("form", { class: "form" });
    // The own password needs the old one, so it has a window of its own.
    const secret = user.id !== app.user.id;
    const kept = user.limits ?? Object.fromEntries((usual[kindOf(user)] ?? []).map((key) => [key, true]));
    form.append(
      ...columns.map(([key, label]) => field(label, key, user[key] ?? "", { required: key === "name", ...(key === "code" && !user.id ? { placeholder: "automat" } : {}) })),
      ...(secret ? [secretPair(user.has_password ? "Parolă nouă (goală: rămâne cea de acum)" : "Parolă")] : []),
      // A new user starts with every right of the reference program; to send e-mail is given by hand.
      el("fieldset", {}, el("legend", {}, "Drepturi de operare"),
        choice("Tip utilizator", "kind", kinds, kindOf(user)),
        el("p", { class: "note" }, "Numai un utilizator Admin poate opera pe luni închise."),
        newLine(),
        ...rights.map(([key, label]) => check(label, key, user.rights?.[key] ?? (!user.id && key !== "mail"))),
        user.id ? null : el("p", { class: "note" }, "Un utilizator nou le are pe toate, mai puțin e-mail: debifați ce nu îi dați.")),
      el("fieldset", {}, el("legend", {}, "Restricții"), ...limits.map(([key, label]) => check(label, key, kept[key]))),
      el("div", { class: "bar" },
        button("_Salvez", async () => {
          const v = values(form);
          const name = form.querySelector("[name=name]");
          if (!v.name) throw wrong(name, "Scrieți numele cu care se autentifică");
          const password = secret ? typedPair(form) : null;
          const body = {
            ...(password ? { password } : {}),
            ...Object.fromEntries(columns.map(([key]) => [key, v[key]])), admin: v.kind === "admin",
            kind: v.kind === "admin" ? "standard" : v.kind,
            limits: Object.fromEntries(limits.map(([key]) => [key, v[key]])),
            denied_accounts: user.denied_accounts ?? [], denied_warehouses: user.denied_warehouses ?? [],
            rights: Object.fromEntries(rights.map(([key]) => [key, v[key]])),
            denied_screens: user.denied_screens ?? [], denied_companies: user.denied_companies ?? [], denied_before: user.denied_before ?? [],
          };
          // An agent is told apart by the identity card of its record in "Agenți", as in the reference program.
          if (body.kind === "agent" && app.firm) {
            const card = (text) => text.replace(/[^a-z0-9]/gi, "").toUpperCase();
            const agents = await book("GET", "/agents");
            if (!agents.some((a) => card(`${a.id_series}${a.id_number}`) === card(body.identity) && card(body.identity))) {
              return say("Introduceți întâi, în ecranul Agenți, agentul cu aceeași serie și număr de CI", true);
            }
          }
          if (secret && !password && !user.has_password
            && !await ask(`Fără parolă, ${v.name.toUpperCase()} nu se poate autentifica. Salvați totuși?`)) return form.querySelector("[name=password]").focus();
          const saved = await api(user.id ? "PUT" : "POST", user.id ? `/api/users/${user.id}` : "/api/users", body);
          app.userChosen = saved.id;
          await open("users");
          say(saved.has_password ? `Salvat: ${saved.name}` : `Salvat: ${saved.name}. Fără parolă nu se poate autentifica`);
        }, { class: "main" }),
        button("_Renunț", () => holder.replaceChildren())));
    const type = form.querySelector("[name=kind]");
    type.addEventListener("change", () => {
      for (const [key] of limits) form.querySelector(`[name=${key}]`).checked = (usual[type.value] ?? []).includes(key);
    });
    holder.replaceChildren(form);
    form.querySelector("[name=name]").focus();
    // The lists below save each tick at once, for the user they name. A new one has none yet.
    if (!user.id) {
      below.replaceChildren(el("p", { class: "note" }, "Opțiunile de meniu și societățile fără acces se aleg aici, după ce salvați utilizatorul nou."));
      const gone = new MutationObserver(() => {
        if (form.isConnected) return;
        gone.disconnect();
        if (selected && below.isConnected) rightsOf(selected);
      });
      gone.observe(root, { childList: true, subtree: true });
    }
  };
  const setPassword = (user) => {
    if (user.id === app.user.id) return ownAccount();
    const form = el("form", { class: "form" }, secretPair("Parolă nouă"));
    form.append(el("div", { class: "bar" },
      button("_Salvez", async () => {
        const password = typedPair(form);
        if (!password) throw wrong(form.querySelector("[name=password]"), "Scrieți parola nouă");
        await api("PUT", `/api/users/${user.id}/password`, { password });
        await open("users");
        say(`Parola utilizatorului ${user.name} a fost setată`);
      }, { class: "main" }),
      button("_Renunț", () => holder.replaceChildren())));
    holder.replaceChildren(el("h2", {}, `Parola utilizatorului ${user.name}`), form);
    form.querySelector("input").focus();
  };
  const chosen = (work) => () => (selected ? work(selected) : say("Selectați un utilizator", true));
  // As in the reference program, the menu options and the companies stand under the list, and a tick is saved
  // at once. An Admin has everything, so nothing of it can be closed.
  const closed = (user, title, list, head, rows) => {
    const taken = new Set(user[list === "screens" ? "denied_screens" : "denied_companies"] ?? []);
    const ticks = rows.map(([value]) => el("input", { type: "checkbox", "data-list": list, value, checked: taken.has(value), disabled: user.admin, "aria-label": `Fără acces: ${value}` }));
    const store = guarded(async () => {
      const values_ = ticks.filter((box) => box.checked).map((box) => box.value);
      const saved = await api("PUT", `/api/users/${user.id}`, { ...user, has_password: undefined, [list === "screens" ? "denied_screens" : "denied_companies"]: values_ });
      Object.assign(user, saved);
      say(`Drepturile au fost salvate pentru ${user.name}`);
    });
    for (const box of ticks) box.addEventListener("change", store);
    const all = (on) => () => { for (const box of ticks) box.checked = on; return store(); };
    return el("section", {}, el("h2", {}, title),
      el("p", { class: "note" }, user.admin ? "Administratorul are acces la tot." : "Bifa înseamnă că utilizatorul NU are acces."),
      el("div", { class: "bar" }, button("Blochez tot", all(true), { disabled: user.admin }), button("Permit tot", all(false), { disabled: user.admin })),
      table_(["Fără acces", ...head], rows.map((cells, at) => [ticks[at], ...cells.slice(1)])));
  };
  const rightsOf = (user) => below.replaceChildren(
    closed(user, `Opțiuni de meniu: ${user.name}`, "screens", ["Opțiune"], known.map((s) => [s, labels.get(s) ?? s])),
    closed(user, `Societăți: ${user.name}`, "companies", ["Cod", "Denumire"], firms.map((f) => [f.code, f.code, f.name])));
  const table = grid([...columns.map(([key, label]) => text(label, key)),
    { title: "Tip", show: (u) => kinds.find(([key]) => key === kindOf(u))?.[1] ?? "" },
    { title: "Drepturi", show: (u) => (u.admin ? "toate" : rights.filter(([k]) => u.rights[k]).map(([, l]) => l.replace("Poate ", "")).join(", ")) },
    { title: "Parolă", show: (u) => (u.has_password ? "da" : "nu") }, { title: "Pasul al doilea la intrare", show: (u) => (second.includes(u.id) ? "da" : "nu") }], rows, { selected: (u) => u.id === app.userChosen, remember: (u) => { selected = u; app.userChosen = u.id; rightsOf(u); } });
  const kept = rows.find((u) => u.id === app.userChosen);
  if (kept) { selected = kept; rightsOf(kept); }
  show(root, "Utilizatori",
    el("div", { class: "bar" },
      button("_Adaug", () => edit({})),
      button("_Modific", chosen(edit)),
      button("_Șterg", chosen(async (u) => {
        if (!(await ask(`Ștergeți utilizatorul ${u.name}?`))) return;
        await api("DELETE", `/api/users/${u.id}`);
        await open("users");
      })),
      button("Schimb _parola utilizatorului", chosen(setPassword)),
      button("Opresc pasul al doilea al utilizatorului", chosen(async (u) => {
        if (!second.includes(u.id)) return say(`${u.name} nu are pasul al doilea pornit`, true);
        if (u.id === app.user.id) return ownAccount();
        if (!(await ask(`${u.name} a pierdut telefonul și codurile de rezervă? Fără pasul al doilea va intra numai cu parola.`))) return;
        await api("DELETE", `/api/users/${u.id}/second-step`);
        await open("users");
        say(`${u.name} intră acum numai cu parola`);
      }), { title: "Codul din telefon, cerut după parolă" }),
      button("Conturi și gestiuni", chosen((u) => {
        if (!app.firm) return say("Alegeți întâi o societate", true);
        if (u.admin) return say("Utilizatorul de tip Admin are acces la toate", true);
        return scopedRights(u, holder);
      })),
      button("Jurnal operații", chosen(async (u) => { app.log = { user: u.name, from: "", to: "", source: "firm" }; await open("log"); })),
      quickSearch(() => table)),
    holder, table, below);
}

// The server keeps some details as the program names them inside.
const logScreens = { labels: "Etichete", offers: "Liste de oferte", warranty: "Certificat de garanție" };
const logDevices = { fiscalnet: "FiscalNet", fprint: "FiscalWire sau Fisco", dxprint: "DxPrint", succesm7: "SuccesM7DRV" };
function detailOf({ action, detail }) {
  if (action === "setări ecran") return logScreens[detail] ?? detail;
  if (action === "setări casă de marcat") return logDevices[detail] ?? detail;
  return /^\d{4}-(0[1-9]|1[0-2])$/.test(detail) ? monthTitle(detail).toLowerCase() : detail;
}

async function log(root) {
  const state = (app.log ??= { user: "", from: "", to: "", source: app.firm ? "firm" : "program" });
  const source = app.firm ? state.source : "program";
  const filter = query(Object.fromEntries(["user", "from", "to", "kind"].filter((k) => state[k]).map((k) => [k, state[k]])));
  const rows = source === "firm" ? await call("GET", `/${app.firm.code}/log${filter}`) : await api("GET", `/api/access-log${filter}`);
  const bar = el("div", { class: "bar" },
    field("Utilizator", "user", state.user),
    field("De la", "from", state.from, { type: "date" }),
    field("Până la", "to", state.to, { type: "date" }),
    choice("Operații", "kind", [["", "Toate"], ["adăugare", "Adăugări"], ["modificare", "Modificări"], ["ștergere", "Ștergeri"], ["validare", "Validări"], ["devalidare", "Devalidări"]], state.kind ?? ""));
  // The two pages stand over the filters, which hold for both.
  const tabs = el("div", { class: "bar tabs" }, ...[["firm", "Operații în societate"], ["program", "Autentificări și administrare"]].map(([key, label]) =>
    button(label, async () => { state.source = key; await open("log"); }, { "aria-pressed": String(source === key), disabled: key === "firm" && !app.firm })));
  bar.addEventListener("change", guarded(async () => {
    Object.assign(state, values(bar), { user: values(bar).user.toUpperCase() });
    await open("log");
  }));
  const table = grid([{ title: "Data și ora", show: (r) => localTime(r.at) },
    text("Utilizator", "user"), text("Operația", "action"), { title: "Detalii", key: "detail", show: detailOf }], rows);
  show(root, "Jurnal operare", tabs, bar, table,
    el("div", { class: "bar" }, button("Raport de activitate", () => activityReport(state), { disabled: source !== "firm" })));
}

/** Prints, for each day of one user, when the work began and ended and how much was done. */
async function activityReport(state) {
  if (!state.user) return say("Scrieți întâi utilizatorul", true);
  const days = await call("GET", `/${app.firm.code}/log/activity${query(Object.fromEntries(["user", "from", "to"].filter((k) => state[k]).map((k) => [k, state[k]])))}`);
  if (!days.length) return say("Utilizatorul nu are operații în perioada aleasă", true);
  const hours = (seconds) => `${Math.floor(seconds / 3600)}:${String(Math.floor(seconds / 60) % 60).padStart(2, "0")}`;
  const total = (key) => days.reduce((sum, d) => sum + d[key], 0);
  const line = (title, first, last, d) => [title, first, last, d.added, d.modified, d.deleted, d.validated, d.devalidated,
    hours(d.span), hours(d.breaks), hours(d.span - d.breaks), d.span > d.breaks ? ((d.added + d.modified) / ((d.span - d.breaks) / 60)).toFixed(2) : ""];
  const sums = Object.fromEntries(["added", "modified", "deleted", "validated", "devalidated", "span", "breaks"].map((key) => [key, total(key)]));
  printSheet(el("h1", {}, `Raport de activitate: ${state.user}`), el("p", {}, app.firm.name),
    table_(["Data", "Prima operație", "Ultima operație", "Adăugate", "Modificate", "Șterse", "Validate", "Devalidate", "Ore lucrate", "Ore pauză (peste 10 min.)", "Operat efectiv", "Adăugate și modificate pe minut"],
      [...days.map((d) => line(roDate(d.date), d.first, d.last, d)), line("Total", "", "", sums)]));
}

export const account = { users, log };
