// "Conectare la ANAF": the assistant that leads a user from nothing to a working access. Every
// office registers an application of its own at ANAF, once, for all its companies.
import { NAME, links, listed, path, services, words } from "./anaf-links.js";
import { panel } from "./common.js";
import { inWindow, tell } from "./shell.js";
import { app, ask, book, button, call, el, field, guarded, iso, roDate, say, values, wrong } from "./ui.js";

const day = (seconds) => roDate(iso(new Date(seconds * 1000)));
/** The user says that the application is made; only the next step can prove it. */
const MADE = "libreconta.anaf.made";
export const external = (text, url) => el("a", { class: "button", href: url, target: "_blank", rel: "noreferrer noopener" }, text);

/** A value to be typed at ANAF, with a button that copies it. */
function copied(label, value) {
  const input = el("input", { value, readonly: true, "aria-label": label });
  const copy = button("Copiez", async () => {
    input.select();
    // Without HTTPS the browser gives no clipboard to a page; the old way still works.
    await (navigator.clipboard?.writeText(value) ?? Promise.reject()).catch(() => document.execCommand("copy"));
    copy.textContent = "Copiat";
    setTimeout(() => { copy.textContent = "Copiez"; }, 1500);
  });
  return el("div", { class: "copied" }, el("span", {}, label), input, copy);
}

/** Opens the page of ANAF and gives the address with which it sends the user back. */
function answerOf(url, redirect, outside) {
  return new Promise((resolve, reject) => {
    const channel = new BroadcastChannel("libreconta.anaf");
    const end = (work) => { channel.close(); removeEventListener("anaf", back); work(); };
    // Our own window catches the answer before it is loaded.
    const back = ({ detail }) => end(() => (detail ? resolve(detail) : reject(new Error("Fereastra ANAF a fost închisă înainte de autorizare. Apăsați din nou „Conectez”"))));
    channel.addEventListener("message", ({ data }) => {
      if (!data?.address) return;
      channel.postMessage("taken");
      end(() => resolve(data.address));
    });
    addEventListener("anaf", back);
    if (inWindow && !outside) tell(`anaf:${redirect}|${url}`);
  });
}

/** What to do when ANAF sends the user back without an access. `said` is its reason. */
function refusal(said, redirect) {
  const denied = said.includes("(access_denied)");
  const again = inWindow ? "Apăsați din nou „Conectez”. Fereastra ANAF se deschide de fiecare dată curată, deci puteți alege alt certificat."
    : "Browserul ține minte certificatul ales până îl închideți de tot. Închideți-l, deschideți din nou LibreConta și reveniți la pasul „Certificatul”.";
  return [el("p", { class: "bad" }, said),
    denied ? el("ol", {},
      el("li", {}, again, " Certificatul trebuie să aibă drept în SPV pentru societate."),
      el("li", {}, "La ANAF, în „Detalii aplicație”, verificați că apar ", el("strong", {}, services.join(", ")), ` și că ${words.callback} este `, el("strong", {}, redirect), "."),
      el("li", {}, "Aplicațiile înregistrate de curând sunt uneori refuzate, deși totul este corect. Încercați din nou peste o zi sau două; codurile rămân salvate."),
      el("li", {}, "Dacă refuzul rămâne, scrieți la ANAF motivul din paranteză, numele aplicației și data înregistrării ei.")) : null,
    denied ? el("div", { class: "bar" }, external("Scriu la ANAF", links.contact)) : null].filter(Boolean);
}

/** The four steps. `status` is what the server says about the access; `reload` draws the screen again. */
function steps(status, reload) {
  const hasCodes = Boolean(status.client_id && status.has_secret);
  const made = hasCodes || localStorage.getItem(MADE) === "1";
  const done = [status.account, made, hasCodes, status.connected];
  let current = done.indexOf(false) < 0 ? 3 : done.indexOf(false);
  const redirect = () => (hasCodes && status.redirect_uri) || status.callback;
  const list = el("ol", { class: "steps" });
  const go = (at) => { current = at; draw(); };

  const account = () => [
    el("p", {}, "Contul de la ANAF este al dumneavoastră. Se face o singură dată pentru tot biroul, oricâte societăți aveți. Pregătiți actul de identitate, telefonul și e-mailul: ANAF trimite un cod."),
    el("div", { class: "bar" }, external("Am cont cu utilizator și parolă", links.accountAdded), external("Nu am cont, sau am numai certificat", links.accountNew),
      external("Filmul ANAF", links.film)),
    el("div", { class: "bar" }, button("Contul este gata", async () => { await book("PUT", "/spv/account", { there: true }); await reload(); }, { class: "main" }))];

  const application = () => [
    el("p", {}, "Autentificați-vă la ANAF cu utilizatorul și parola, apoi mergeți la: ", el("strong", {}, path.join(" › ")), "."),
    el("div", { class: "bar" }, external("Deschid ANAF", links.login)),
    el("p", {}, "Completați acolo:"),
    copied(words.name, NAME),
    copied(words.callback, status.callback),
    el("p", {}, "Bifați ", el("strong", {}, services.join(" și ")), ", apoi apăsați butonul care generează ", el("strong", {}, words.id), "."),
    status.callback.startsWith("https://localhost") ? el("p", { class: "note" }, "Adresa duce la calculatorul dumneavoastră, nu pe internet. Așa trebuie: numai LibreConta citește răspunsul.") : "",
    el("div", { class: "bar" }, button("Aplicația este făcută", () => { localStorage.setItem(MADE, "1"); go(2); }, { class: "main" }))];

  const codes = () => {
    const form = el("form", { class: "codes" },
      field(words.id, "client_id", status.client_id),
      field(status.has_secret ? `${words.secret} (păstrat; lipiți-l numai ca să îl schimbați)` : words.secret, "client_secret", "", { type: "password", autocomplete: "off" }),
      el("details", {}, el("summary", {}, "Aplicația are altă adresă de răspuns"),
        field(`${words.callback}, literă cu literă ca la ANAF`, "redirect_uri", redirect())));
    const input = (name) => form.querySelector(`[name=${name}]`);
    form.append(el("div", { class: "bar" }, button("Verific și salvez", async () => {
      const v = values(form);
      if (!v.client_id) throw wrong(input("client_id"), `Lipiți codul ${words.id}`);
      if (!v.client_secret && !(status.has_secret && v.client_id === status.client_id)) throw wrong(input("client_secret"), `Lipiți codul ${words.secret}`);
      let { client_id, client_secret } = v;
      let asked = null;
      try { asked = (await book("POST", "/spv/check", { client_id, client_secret })).found; } catch (error) {
        // ANAF may be down just now; the codes are kept and step 4 will tell.
        if (!/răspuns|răspunde/i.test(error.message)) throw error;
      }
      if (asked === "unknown") throw wrong(input("client_id"), `ANAF nu cunoaște acest ${words.id}. Copiați-l din nou, cu butonul de lângă el`);
      if (asked === "secret") throw wrong(input("client_secret"), `${words.secret} nu este al acestei aplicații. Copiați-l din nou, cu butonul de lângă el`);
      if (asked === "swapped") [client_id, client_secret] = [client_secret, client_id];
      await book("PUT", "/spv/application", { client_id, client_secret, redirect_uri: v.redirect_uri || status.callback });
      await reload();
      say(asked === "swapped" ? "Codurile erau inversate; au fost puse la locul lor" : asked ? "ANAF recunoaște codurile" : "Codurile au fost salvate. ANAF nu răspunde acum, așa că nu au putut fi verificate");
    }, { class: "main" })));
    return [el("p", {}, `Deschideți aplicația din lista ANAF. Lângă fiecare cod este un buton de copiere; ${words.secret} se vede după ce apăsați ochiul.`), form];
  };

  const certificate = () => {
    const paste = field("Adresa la care v-a trimis ANAF", "authorization", "", { placeholder: "lipiți aici adresa întreagă" });
    const byHand = el("div", { hidden: true },
      el("p", {}, status.callback.startsWith("https://localhost") ? "După PIN, browserul arată o pagină care nu se deschide. Este în regulă: copiați adresa ei din bara de sus și lipiți-o aici, în cel mult un minut."
        : "După PIN, ANAF vă aduce înapoi și LibreConta preia singur răspunsul. Dacă nu, copiați aici adresa paginii."), paste);
    const refused = el("div", { class: "refusal", role: "alert", hidden: true });
    const finish = async (address) => {
      let now;
      try { now = await book("POST", "/spv/code", { code: address }); } catch (error) {
        // Only the server knows whether the address answers the last try.
        if (!error.message.startsWith("ANAF a refuzat")) throw error;
        // It stays on the screen: a message that goes away does not help here.
        refused.replaceChildren(...refusal(error.message, redirect()));
        refused.hidden = false;
        refused.scrollIntoView({ block: "nearest" });
        return;
      }
      await reload();
      say(now.tested ? "Conectat la ANAF" : "Conectat. Serviciul de probă al ANAF nu a răspuns, dar codul de acces este bun");
    };
    let waits = false;
    paste.querySelector("input").addEventListener("input", guarded(async (event) => {
      const address = event.target.value;
      if (!/[?&](code|error)=/.test(address)) return;
      // "Conectez" waits for this answer; else the button would stay pressed.
      if (waits) dispatchEvent(new CustomEvent("anaf", { detail: address }));
      else await finish(address);
    }));
    const connect = (outside) => async () => {
      refused.hidden = true;
      // A tab must open on the click itself; it gets its address when the server has made it.
      const tab = inWindow && !outside ? null : window.open("about:blank", "_blank");
      try {
        if (!status.enabled) { await book("PUT", "/spv/switch", { on: true }); status.enabled = true; }
        const { url } = await book("POST", "/spv/authorization", {});
        if (tab) tab.location = url;
        else if (!inWindow || outside) byHand.append(external("Deschid pagina ANAF", url));
        byHand.hidden = inWindow && !outside;
        waits = true;
        const address = await answerOf(url, redirect(), outside).finally(() => { waits = false; });
        await finish(address);
      } catch (error) { tab?.close(); throw error; }
    };
    return [el("p", {}, "Introduceți tokenul în calculator (sau porniți certificatul din cloud), apăsați „Conectez”, alegeți certificatul și scrieți PIN-ul. Certificatul trebuie să aibă drepturi în SPV pentru societate."),
      el("div", { class: "bar" }, button("Conectez", connect(false), { class: "main" }),
        inWindow ? button("Certificatul nu apare: încerc în browser", connect(true)) : null), refused, byHand];
  };

  const titles = ["Cont la ANAF", "Aplicația", "Cele două coduri", "Certificatul"];
  const bodies = [account, application, codes, certificate];
  const draw = () => list.replaceChildren(...titles.map((name, at) => el("li", { class: at === current ? "now" : done[at] ? "done" : "", "aria-current": at === current ? "step" : null },
    el("h3", {}, el("button", { type: "button", class: "step", disabled: at > 0 && !done[at - 1] && at !== current, onclick: () => go(at) }, el("span", { class: "number", "aria-label": done[at] ? "făcut" : `pasul ${at + 1}` }, done[at] ? "✓" : String(at + 1)), name)),
    ...(at === current ? bodies[at]() : []))));
  draw();
  return list;
}

/** The access is gone here, but ANAF did not say that it is cancelled there. */
function stillGood(until) {
  const dialog = panel("Codul de acces a fost șters", el("p", {}, "LibreConta nu îl mai are și nu mai trimite nimic cu el."),
    el("p", {}, `ANAF nu a confirmat că l-a anulat. Cine l-ar fi copiat înainte îl mai poate folosi până la ${day(until)}.`),
    el("p", {}, "Dacă bănuiți asta, ștergeți aplicația LibreConta la ANAF: ", el("strong", {}, listed.join(" › ")), "."),
    el("div", { class: "bar" }, external("Deschid ANAF", links.login), button("Închid", () => dialog.close(), { class: "main" })));
}

/** Which companies use the access. One certificate serves all those that it sees in SPV. */
async function companies(reload) {
  const [all, on] = await Promise.all([call("GET", ""), book("GET", "/spv/companies")]);
  if (all.length < 2) return "";
  const form = el("form", { class: "companies-on" }, ...all.map((c) => el("label", { class: "check" }, el("input", { type: "checkbox", value: c.code, checked: on.includes(c.code) }), `${c.code} ${c.name}`)));
  form.append(el("div", { class: "bar" }, button("Salvez societățile", async () => {
    await book("PUT", "/spv/companies", { codes: [...form.querySelectorAll("input:checked")].map((i) => i.value) });
    await reload();
    say("Societățile care folosesc conexiunea au fost salvate");
  })));
  return el("div", {}, el("h3", {}, "Societățile care folosesc conexiunea"), el("p", { class: "note" }, "Certificatul trebuie să aibă drepturi în SPV pentru fiecare dintre ele."), form);
}

/** The connection to SPV: only an Admin turns it on, after a warning, and goes through the steps. */
export function connection(status, reload) {
  const node = el("section", { class: "anaf" }, el("h2", {}, "Conexiunea cu ANAF (SPV)"),
    el("p", { class: status.enabled ? "bad" : "note" }, status.enabled
      ? "Conexiunea este pornită: programul trimite către ANAF facturile, notificările e-Transport și codurile fiscale ale acestei societăți."
      : "Conexiunea este oprită: programul nu trimite nimic către ANAF."));
  if (!app.user.admin) {
    if (status.connected) node.append(el("p", {}, "Conectat la ANAF."));
    node.append(el("p", { class: "note" }, "Numai un utilizator Admin poate porni conexiunea și genera codul de acces."));
    return node;
  }
  node.append(el("div", { class: "bar" }, button(status.enabled ? "Opresc conexiunea" : "Pornesc conexiunea cu ANAF", async () => {
    await book("PUT", "/spv/switch", { on: !status.enabled });
    await reload();
  })));
  const holder = el("div");
  if (status.connected) {
    node.append(el("p", { class: "connected" }, el("strong", {}, "✓ Conectat. "), `Programul își reînnoiește singur accesul până la ${day(status.refresh_expires)}; atunci este nevoie din nou de certificat. Codul nu se afișează.`),
      status.redirect_uri !== status.callback && !status.callback.startsWith("https://localhost") ? el("p", { class: "bad" }, `Serverul are acum altă adresă. Adăugați la ANAF, la aplicația LibreConta, și ${words.callback} ${status.callback}, altfel următoarea conectare nu se întoarce aici.`) : "",
      el("div", { class: "bar" }, button("Conectez din nou", () => holder.replaceChildren(steps(status, reload))), button("Șterg codul de acces", async () => {
        if (!await ask("Ștergeți codul de acces SPV? LibreConta îl uită și cere la ANAF anularea lui.")) return;
        const now = await book("DELETE", "/spv/access");
        await reload();
        if (now.cancelled) say("Codul de acces a fost șters, iar ANAF l-a anulat");
        else if (now.cancelled === false) stillGood(now.lasted);
      })), holder);
    companies(reload).then((list) => node.append(list), () => {});
  } else {
    node.append(el("p", {}, "Patru pași, o singură dată pentru tot biroul. Programul ține minte unde ați rămas."), steps(status, reload),
      el("p", { class: "note" }, "Continuați și fără ANAF: programul face fișierul fiecărei facturi, iar dumneavoastră îl încărcați în SPV. Conectarea se poate face oricând."));
  }
  return node;
}
