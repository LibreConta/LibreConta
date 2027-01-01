// The page "Client-Server": who reaches the program, by what name, with what certificate, who is
// inside right now, and starting with the computer.
import { api } from "./auth.js";
import { fileField } from "./file-field.js";
import { button, el, field, grid, guarded, localTime, open, roDate, say, values, wrong } from "./ui.js";

const external = (text, url) => el("a", { href: url, target: "_blank", rel: "noreferrer noopener" }, text);
const pick = (name, value, title, about, chosen) => el("label", { class: "pick" }, el("input", { type: "radio", name, value, checked: value === chosen }), el("span", {}, el("strong", {}, title), el("span", { class: "note" }, about)));
const picked = (form, name) => form.querySelector(`[type=radio][name="${name}"]:checked`)?.value;

/** A text to take elsewhere, with its button. */
export function toCopy(value, rows = 1) {
  const area = el(rows > 1 ? "textarea" : "input", { readonly: true, "aria-label": "Text de copiat", spellcheck: false, ...(rows > 1 ? { rows } : {}) });
  area.value = value;
  const copy = button("Copiez", async () => {
    area.select();
    await (navigator.clipboard?.writeText(value) ?? Promise.reject()).catch(() => document.execCommand("copy"));
    copy.textContent = "Copiat";
    setTimeout(() => { copy.textContent = "Copiez"; }, 1500);
  });
  return el("div", { class: "to-copy" }, area, copy);
}

const nginx = (s, name) => `server {
    listen 443 ssl;
    server_name ${name};
    ssl_certificate     /etc/ssl/${name}.crt;
    ssl_certificate_key /etc/ssl/${name}.key;
    client_max_body_size 512m;
    location / {
        proxy_pass http://${s.proxies.every((p) => p.startsWith("127.")) ? "127.0.0.1" : "ADRESA-ACESTUI-CALCULATOR"}:${s.proxy_port};
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_read_timeout 20m;
    }
}`;
const caddy = (s, name) => `${name} {
    reverse_proxy ${s.proxies.every((p) => p.startsWith("127.")) ? "127.0.0.1" : "ADRESA-ACESTUI-CALCULATOR"}:${s.proxy_port}
}`;

/** What Windows must allow before another computer gets in: the ports, on a network that is not public. */
const allow = (ports) => `netsh advfirewall firewall add rule name="LibreConta" dir=in action=allow protocol=TCP localport=${[...new Set(ports)].join(",")} profile=private,domain`;

/** The settings, in the order in which a person thinks: for whom, by what name, who encrypts. */
function settingsForm(state, reload, windows) {
  const s = state.settings;
  const reach = s.https !== "none" ? "name" : s.bind === "own" ? "own" : "office";
  const form = el("form", { class: "form server" });
  const office = el("fieldset", {}, el("legend", {}, "Rețeaua firmei"),
    field("Adresa la care răspunde", "bind", s.bind === "all" || s.bind === "own" ? "" : s.bind, { placeholder: "toate rețelele", list: "own-addresses" }),
    field("Portul", "port", s.port || "", { placeholder: location.port || "7340", inputmode: "numeric" }),
    field("Nume, dacă are (separate prin spațiu)", "office_names", s.names.join(" "), { placeholder: "ex. conta.firma.local" }),
    el("p", { class: "note" }, "Lăsați goale câmpurile pe care nu le știți. Datele trec necriptate, deci numai prin rețeaua firmei: din internet programul nu răspunde așa."));
  const free = el("div", { class: "way" }, field("E-mail, pentru anunțurile Let's Encrypt (opțional)", "email", s.email, { type: "email" }),
    el("label", { class: "check" }, el("input", { type: "checkbox", name: "agreed", checked: s.agreed }), el("span", {}, "Accept ", external("termenii Let's Encrypt", "https://letsencrypt.org/repository/"))),
    el("p", { class: "note" }, "Programul cere certificatul și îl reînnoiește singur. Este nevoie de un nume din domeniul firmei care arată spre acest loc, și de porturile 80 și 443 trimise din router la acest calculator."));
  const upload = async (event) => {
    const [chain, key] = ["chain_file", "key_file"].map((name) => form.querySelector(`[name=${name}]`).files[0]);
    if (!chain || !key) return;
    const made = await api("POST", "/api/maintenance/network/certificate", { chain: await chain.text(), key: await key.text() });
    form.querySelector("[name=chain]").value = made.chain;
    form.querySelector("[name=key]").value = made.key;
    event.target.value = "";
    say("Fișierele au fost primite. Apăsați Salvez ca să fie folosite.");
  };
  const file = (label, name, accept) => el("label", {}, label, fileField(el("input", { type: "file", name, accept, onchange: guarded(upload) })));
  const own = el("div", { class: "way" }, file("Alegeți certificatul (.crt, .pem)", "chain_file", ".crt,.pem,.cer"), file("Alegeți cheia (.key, .pem)", "key_file", ".key,.pem"),
    field("sau calea certificatului pe acest calculator", "chain", s.chain), field("și calea cheii", "key", s.key),
    el("p", { class: "note" }, "Fișierele se recitesc singure la fiecare oră, deci un certificat reînnoit de alt program este luat fără repornire."));
  const samples = el("div");
  const drawSamples = () => {
    const now = collect(form, s);
    const name = now.names[0] || "conta.firma.ro";
    samples.replaceChildren(el("details", {}, el("summary", {}, "Exemplu pentru Caddy"), toCopy(caddy(now, name), 3)), el("details", {}, el("summary", {}, "Exemplu pentru nginx"), toCopy(nginx(now, name), 15)));
  };
  const proxy = el("div", { class: "way" }, field("Portul pentru proxy", "proxy_port", s.proxy_port, { inputmode: "numeric" }), field("Adresa proxy-ului", "proxies", s.proxies.join(" ")),
    el("p", { class: "note" }, "Numai proxy-ul este ascultat pe acest port. 127.0.0.1 înseamnă că proxy-ul este chiar pe acest calculator."), samples);
  const ways = { letsencrypt: free, own, proxy };
  const name = el("fieldset", {}, el("legend", {}, "Internet, cu HTTPS"),
    field("Numele (separate prin spațiu, primul este cel principal)", "names", s.names.join(" "), { placeholder: "ex. conta.firma.ro" }),
    el("div", { class: "picks" }, el("span", {}, "Cine face HTTPS:"),
      pick("https", "letsencrypt", "Certificat gratuit", "Let's Encrypt, cerut de program", s.https === "none" ? "letsencrypt" : s.https),
      pick("https", "own", "Certificatul firmei", "aveți deja fișierele", s.https),
      pick("https", "proxy", "Un proxy din față", "nginx, Caddy și altele", s.https)),
    free, own, proxy,
    el("details", { class: "way ports" }, el("summary", {}, "Alte porturi și altă adresă"),
      field("Portul HTTPS", "https_port", s.https_port, { inputmode: "numeric" }), field("Portul HTTP", "http_port", s.http_port, { inputmode: "numeric" }),
      field("Adresa la care răspunde", "public_bind", s.bind === "all" || s.bind === "own" ? "" : s.bind, { placeholder: "toate rețelele", list: "own-addresses" }),
      el("p", { class: "note" }, "Let's Encrypt întreabă din internet mereu la 80 sau 443. Alte numere sunt bune numai dacă routerul trimite 80 și 443 la ele.")),
    el("p", { class: "note" }, "Un Admin intră din internet numai cu pasul al doilea pornit: „Contul meu”, sus în dreapta. Porniți-l înainte de a pleca din firmă."));
  const firewall = el("div", { class: "firewall" });
  const drawFirewall = (who, way) => {
    const now = collect(form, s);
    const near = now.proxies.every((p) => p.startsWith("127."));
    firewall.hidden = !windows || who === "own" || (who === "name" && way === "proxy" && near);
    if (firewall.hidden) return;
    const ports = who === "office" ? [now.port || Number(location.port) || 7340] : way === "proxy" ? [now.proxy_port] : [now.https_port, now.http_port];
    firewall.replaceChildren(
      el("p", { class: "note" }, "Firewall-ul Windows oprește celelalte calculatoare până îi permiteți programul. Dacă Windows întreabă, un administrator alege rețelele private. Dacă nu întreabă (un serviciu nu are unde), scrieți în Command Prompt, deschis ca administrator:"),
      toCopy(allow(ports), 2),
      el("p", { class: "note" }, "Rețeaua firmei trebuie să fie „privată” în setările Windows. Dacă accesul a fost refuzat o dată, ștergeți întâi, la regulile de intrare din Windows Defender Firewall, regulile LibreConta care blochează."));
  };
  const draw = () => {
    const [who, way] = [picked(form, "reach"), picked(form, "https")];
    drawFirewall(who, way);
    office.hidden = who !== "office";
    name.hidden = who !== "name";
    form.querySelector("[name=names]").required = who === "name";
    form.querySelector("[name=agreed]").required = who === "name" && way === "letsencrypt";
    for (const [key, node] of Object.entries(ways)) node.hidden = key !== way;
    form.querySelector(".ports").hidden = way === "proxy";
    if (way === "proxy") drawSamples();
  };
  const inside = el("label", { class: "check" }, el("input", { type: "checkbox", name: "messages_inside", checked: s.messages_inside }), "Mesajele către alte programe pot pleca și în rețeaua firmei sau la acest calculator");
  form.append(
    el("div", { class: "picks" },
      pick("reach", "own", "Numai acest calculator", "nimeni altcineva nu ajunge la program", reach),
      pick("reach", "office", "Rețeaua firmei", "colegii deschid programul în browser", reach),
      pick("reach", "name", "Și din internet, cu HTTPS", "cu un nume, de oriunde", reach)),
    office, name, firewall, inside, el("datalist", { id: "own-addresses" }, ...state.own.map((a) => el("option", { value: a }))),
    el("div", { class: "bar" }, button("_Salvez", async () => {
      const wanted = collect(form, s);
      if (picked(form, "reach") === "name") {
        if (!wanted.names.length) throw wrong(form.querySelector("[name=names]"), "Scrieți numele, de exemplu conta.firma.ro");
        if (wanted.https === "letsencrypt" && !wanted.agreed) throw wrong(form.querySelector("[name=agreed]"), "Citiți termenii și bifați „Accept termenii Let's Encrypt”");
      }
      const saved = await api("PUT", "/api/maintenance/network", wanted);
      delete form.dataset.dirty;
      await reload();
      const moved = saved.callback !== state.callback;
      say(`${saved.address ? `Programul răspunde la ${saved.address}` : "Programul răspunde numai acestui calculator"}${moved ? ". Adresa pentru ANAF s-a schimbat: vedeți mai jos" : ""}`);
    }, { class: "main" })));
  form.addEventListener("change", (event) => {
    form.dataset.dirty = "1";
    if (event.target.type !== "file") draw();
  });
  draw();
  return form;
}

const words = (text) => text.split(/[\s,;]+/).filter(Boolean);
/** The settings as the server takes them. What is hidden keeps what it had. */
function collect(form, old) {
  const v = values(form);
  const [who, way] = [picked(form, "reach"), picked(form, "https")];
  const number = (text, usual) => Number(text) || usual;
  const place = who === "own" ? "own" : (who === "office" ? v.bind : v.public_bind) || "all";
  return { ...old, bind: place, port: who === "office" ? number(v.port, 0) : old.port, https: who === "name" ? way : "none",
    names: words(who === "name" ? v.names : v.office_names), email: v.email, agreed: v.agreed, chain: v.chain, key: v.key,
    https_port: number(v.https_port, 443), http_port: number(v.http_port, 80), proxy_port: number(v.proxy_port, 7341), proxies: words(v.proxies), messages_inside: v.messages_inside };
}

const mark = (state, text) => el("li", { class: state }, el("span", { class: "mark", "aria-hidden": "true" }, { good: "✓", bad: "✗", unsure: "?" }[state]), text);

/** How it stands now: the address, the certificate, and what was tried. */
function stateOf(state, reload) {
  const { settings: s, status } = state;
  const lines = el("ul", { class: "tried" });
  const draw = (now) => {
    const list = now.closed.map((c) => mark("unsure", c.text));
    if (["letsencrypt", "own"].includes(s.https)) {
      if (now.working) list.push(mark("unsure", "Certificatul se pregătește…"));
      else if (now.problem) list.push(mark("bad", now.problem));
      if (now.good) list.push(mark("good", `Certificatul este bun până la ${roDate(now.until)}${s.https === "letsencrypt" ? ". Programul îl reînnoiește singur" : ""}`));
    }
    lines.replaceChildren(...list);
  };
  draw(status);
  const follow = async () => {
    while (lines.isConnected || !lines.wasShown) {
      await new Promise((r) => { setTimeout(r, 1500); });
      lines.wasShown = true;
      if (!lines.isConnected) return;
      const { status: now } = await api("GET", "/api/maintenance/network");
      draw(now);
      if (!now.working) return;
    }
  };
  if (status.working && s.https !== "none" && s.https !== "proxy") follow().catch(() => {});
  const look = button("Verific legătura", async () => {
    look.disabled = true;
    try {
      const tried = await api("POST", "/api/maintenance/network/look", {});
      lines.replaceChildren(...tried.map((t) => mark(t.good ? "good" : t.unsure ? "unsure" : "bad", t.text)));
    } finally { look.disabled = false; }
  });
  return el("div", {}, state.address ? el("p", {}, "Pe celelalte calculatoare deschideți în browser ", el("strong", {}, state.address), ". Fiecare om intră cu utilizatorul și parola lui.") : "", lines,
    el("div", { class: "bar" }, look, s.https === "letsencrypt" ? button("Cer acum certificatul", async () => {
      await api("POST", "/api/maintenance/network/again", {});
      await reload();
    }) : null),
    state.callback.startsWith("https://localhost") ? "" : el("p", {}, "Pentru ANAF, la aplicația LibreConta din contul dumneavoastră, URL de callback este:", toCopy(state.callback)));
}

/** The browser as a person would call it. */
function browserOf(agent) {
  const name = [["Edg/", "Edge"], ["OPR/", "Opera"], ["Firefox/", "Firefox"], ["Chrome/", "Chrome"], ["Safari/", "Safari"]].find(([sign]) => agent.includes(sign))?.[1] ?? "alt program";
  const system = [["Windows", "Windows"], ["Android", "Android"], ["iPhone", "iPhone"], ["Mac OS", "macOS"], ["Linux", "Linux"]].find(([sign]) => agent.includes(sign))?.[1];
  return system ? `${name}, ${system}` : name;
}
async function sessions() {
  const holder = el("div");
  const draw = async () => {
    const list = await api("GET", "/api/sessions");
    let chosen = null;
    const close = button("Închid sesiunea aleasă", async () => {
      if (!chosen) throw new Error("Alegeți întâi o sesiune din tabel");
      if (chosen.own) throw new Error("Aceasta este sesiunea dumneavoastră: folosiți „Ieșire din cont”");
      await api("DELETE", `/api/sessions/${chosen.number}`);
      await draw();
      say(`Sesiunea utilizatorului ${chosen.user} a fost închisă`);
    });
    holder.replaceChildren(grid([
      { title: "Utilizator", show: (s) => `${s.user}${s.own ? " (dumneavoastră)" : ""}` },
      { title: "De unde", show: (s) => (s.from === "127.0.0.1" ? "acest calculator" : `${s.from}${s.inside ? "" : " (internet)"}`) },
      { title: "Cu ce", show: (s) => browserOf(s.agent) },
      { title: "A intrat", show: (s) => localTime(s.began) }, { title: "Ultima cerere", show: (s) => localTime(s.last) },
    ], list, { onselect: (row) => { chosen = row; }, aside: true }), el("div", { class: "bar" }, close));
  };
  await draw();
  return holder;
}

function starting(service) {
  const text = service.installed ? "Programul pornește odată cu calculatorul, fără să intre nimeni în cont." : "Programul merge numai cât este deschis de cineva. Ca serviciu, pornește odată cu calculatorul, iar colegii lucrează și când nu este nimeni la el.";
  if (service.kind === "windows") {
    return [el("p", {}, text), el("div", { class: "bar" }, button(service.installed ? "Nu mai pornește cu calculatorul" : "Pornește cu calculatorul", async () => {
      await api("PUT", "/api/maintenance/service", { on: !service.installed });
      say(service.installed ? "Programul se oprește. De acum îl porniți din scurtătura lui." : "Programul se închide și pornește ca serviciu. Deschideți-l din nou din scurtătura lui.");
    })), el("p", { class: "note" }, "Windows cere acordul unui administrator al calculatorului.")];
  }
  if (service.kind === "systemd") {
    return [el("p", {}, text), el("p", {}, service.installed ? "Ca să nu mai pornească singur, scrieți în terminal:" : "Scrieți în terminal comanda, apoi opriți programul de acum: serviciul așteaptă datele și pornește în câteva secunde."), toCopy(service.installed ? service.remove : service.make)];
  }
  return [el("p", { class: "note" }, "Pe acest sistem porniți programul din scurtătura lui.")];
}

export async function serverPane() {
  const state = await api("GET", "/api/maintenance/network");
  const service = await api("GET", "/api/maintenance/service");
  const reload = () => open("maintenance");
  return [el("p", { class: "note" }, "Programul rulează pe un singur calculator, iar datele tuturor societăților stau acolo. Pe celelalte nu se instalează nimic. Schimbările contează imediat."),
    settingsForm(state, reload, service.kind === "windows"), stateOf(state, reload),
    el("h2", {}, "Sesiuni deschise"), await sessions(),
    el("h2", {}, "Pornirea cu calculatorul"), ...starting(service),
    el("div", { class: "bar" }, button("Opresc programul", async () => {
      await api("POST", "/api/maintenance/stop", {});
      say("Programul se oprește. Îl porniți din nou din scurtătura lui.");
    }))];
}
