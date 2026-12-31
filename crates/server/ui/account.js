// "Contul meu": the own password, and the second step at sign-in with a code from the phone.
import { api } from "./auth.js";
import { button, el, field, say, values, wrong } from "./ui.js";

const SVG = "http://www.w3.org/2000/svg";
/** The square for the camera of the phone. White around it even on the dark theme, or phones do not read it. */
function square(rows) {
  const size = rows.length + 8;
  const node = document.createElementNS(SVG, "svg");
  node.setAttribute("viewBox", `0 0 ${size} ${size}`);
  node.setAttribute("class", "square");
  node.setAttribute("role", "img");
  node.setAttribute("aria-label", "Cod QR pentru aplicația de pe telefon");
  const path = document.createElementNS(SVG, "path");
  path.setAttribute("d", rows.flatMap((row, y) => [...row].flatMap((bit, x) => (bit === "1" ? [`M${x + 4} ${y + 4}h1v1h-1z`] : []))).join(""));
  node.append(path);
  return node;
}
const password = (label, name, autocomplete) => field(label, name, "", { type: "password", autocomplete, required: true });

function passwordForm(done) {
  const form = el("form", { class: "form" },
    password("Parola actuală", "current", "current-password"), password("Parola nouă", "password", "new-password"), password("Repetă parola", "repeat", "new-password"));
  form.append(el("div", { class: "bar" }, button("Schimb", async () => {
    const v = values(form);
    if (v.password !== v.repeat) throw wrong(form.querySelector("[name=repeat]"), "Nu este aceeași parolă");
    await api("PUT", "/api/password", { current: v.current, password: v.password });
    done();
    say("Parola a fost schimbată");
  }, { class: "main" })));
  return form;
}

/** The second step: off, waiting for the phone, or on. */
async function secondStep(holder) {
  const state = await api("GET", "/api/second-step");
  if (state.on) {
    const form = el("form", { class: "form" }, password("Parola", "password", "current-password"));
    form.append(button("Opresc pasul al doilea", async () => {
      await api("DELETE", "/api/second-step", { password: values(form).password });
      await secondStep(holder);
      say("Pasul al doilea a fost oprit");
    }));
    return holder.replaceChildren(el("p", {}, el("strong", {}, "✓ Pornit. "), "La intrare, după parolă, programul cere codul de pe telefon."),
      el("p", { class: state.spare < 3 ? "bad" : "note" }, `Coduri de rezervă rămase: ${state.spare}.${state.spare < 3 ? " Opriți pasul al doilea și porniți-l din nou ca să primiți altele." : ""}`), form);
  }
  holder.replaceChildren(el("p", {}, "După parolă, programul cere și un cod de pe telefonul dumneavoastră. Cine află parola tot nu intră. Pentru un Admin care lucrează din internet este obligatoriu."),
    el("div", { class: "bar" }, button("Pornesc pasul al doilea", async () => {
      const begun = await api("POST", "/api/second-step", {});
      const form = el("form", { class: "form" }, field("Codul de 6 cifre", "code", "", { inputmode: "numeric", autocomplete: "one-time-code", maxlength: 7 }));
      const confirm = button("Confirm", async () => {
        const { codes } = await api("PUT", "/api/second-step", { code: values(form).code });
        holder.replaceChildren(el("p", {}, el("strong", {}, "✓ Pornit. "), "Notați codurile de rezervă și țineți-le în alt loc decât telefonul. Fiecare merge o singură dată, dacă pierdeți telefonul. Nu se mai arată."),
          el("pre", { class: "spare" }, codes.join("\n")),
          el("div", { class: "bar" }, button("Copiez codurile", async () => {
            const area = el("textarea", {}, codes.join("\n"));
            holder.append(area);
            area.select();
            await (navigator.clipboard?.writeText(codes.join("\n")) ?? Promise.reject()).catch(() => document.execCommand("copy"));
            area.remove();
            say("Codurile au fost copiate");
          }), button("Le-am notat", () => secondStep(holder), { class: "main" })));
      }, { class: "main" });
      form.append(confirm);
      form.addEventListener("submit", (event) => { event.preventDefault(); confirm.click(); });
      holder.replaceChildren(el("ol", { class: "phone" },
        el("li", {}, "Pe telefon, deschideți o aplicație de coduri: Google Authenticator, Microsoft Authenticator, Aegis sau alta."),
        el("li", {}, "Alegeți „adaugă” și îndreptați camera spre pătrat.", square(begun.picture), el("details", {}, el("summary", {}, "Nu pot folosi camera"), el("p", {}, "Scrieți în aplicație cheia ", el("code", {}, begun.secret.match(/.{1,4}/g).join(" "))))),
        el("li", {}, "Scrieți aici codul pe care îl arată aplicația.")), form);
      form.querySelector("input").focus();
    }, { class: "main" })));
}

export async function ownAccount() {
  const holder = el("div");
  const dialog = el("dialog", { class: "account" });
  const close = () => { dialog.close(); dialog.remove(); };
  dialog.append(el("h2", {}, "Contul meu"), el("h3", {}, "Parola"), passwordForm(close), el("h3", {}, "Pasul al doilea la intrare"), holder, el("div", { class: "bar" }, button("Închid", close)));
  await secondStep(holder);
  document.body.append(dialog);
  dialog.showModal();
}
