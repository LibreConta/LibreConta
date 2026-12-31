// The declaration of beneficial owners on the forms of ONRC: "nr. 3a" with a private
// signature, to send online (the former 6A), and "nr. 3" for the counter (the former 6).
import { printSheet } from "./panel.js";
import { app, book, button, check, choice, el, field, open, roDate, say, values } from "./ui.js";

const kinds = [["registration", "înmatriculare"], ["change", "modificare"], ["error", "eroare materială"],
  ["yearly", "anuală pentru persoanele juridice prevăzute la art. 56 alin. (1³) din Legea nr. 129/2019"],
  ["earlier", "art. 56 alin. (1⁴) pentru persoanele juridice înmatriculate în registrul comerțului anterior datei de intrare în vigoare a legii"],
  ["state", "regiile autonome, companiile și societățile naționale și societățile deținute integral sau majoritar de stat conform art. II din OUG 123/2022"]];
const controls = [["a1", "lit. a), pct. 1"], ["a2", "lit. a), pct. 2"], ["d1", "lit. d), pct. 1"], ["d2", "lit. d), pct. 2"], ["d3", "lit. d), pct. 3"], ["d4", "lit. d), pct. 4"]];
const titles = { "3a": "Decl. benef. reali online (formular nr. 3a, fost 6A)", "3": "Decl. benef. reali ghișeu (formular nr. 3, fost 6)" };

const blank = (value, width = 24) => value || ".".repeat(width);
const box = (on) => (on ? "☒" : "☐");
/** "RX 123456" gives the series and the number of an identity card. */
const identity = (text) => {
  const [series, ...number] = (text ?? "").trim().split(/\s+/);
  return [series ?? "", number.join(" ")];
};

/** The printed form, in the order and the words of the official one. */
function paper(formNumber, data, kind) {
  const { company, form, owners, representative } = data;
  const declarant = representative ?? {};
  const [series, number] = identity(declarant.id_series);
  const p = (...parts) => el("p", {}, ...parts);
  const person = ({ person: s, details: d }) => {
    const [idSeries, idNumber] = identity(s.id_series);
    return el("div", { class: "owner" },
      p(`Nume ${blank(s.name)} Prenume ${blank(s.first_name)},`),
      p(`Dată naștere ${d.birth_date ? roDate(d.birth_date) : blank("")}, locul nașterii (localitate) ${blank(d.birth_city)}, (județ/sector/țară) ${blank(d.birth_region)},`),
      p(`CNP ${blank(s.tax_code)}, act identitate CI, seria ${blank(idSeries, 6)}, nr. ${blank(idNumber, 10)}, cetățenie ${blank(s.citizenship, 12)},`),
      p(`domiciliu / reședința: țara ${blank(s.country === "RO" || !s.country ? "România" : s.country)}, localitatea ${blank(s.city)},`),
      p(`str. ${blank(s.street)}, nr. ${blank(s.street_number, 6)}, bloc ${blank(s.block, 4)}, scara ${blank(s.staircase, 4)}, etaj ${blank(s.floor, 4)}, ap. ${blank(s.apartment, 4)}, județ/sector ${blank(s.county || s.sector)},`),
      ...controls.map(([code, label]) => p(`${box(d.control.includes(code))} potrivit prevederilor art. 4 alin. (2) ${label} din Legea nr. 129/2019;`)),
      p(`Descriere: ${blank(d.description, 80)}`));
  };
  const proxy = Boolean(form.proxy_name);
  return [
    p(`Formular nr. ${formNumber}`),
    p("MINISTERUL JUSTIȚIEI — OFICIUL NAȚIONAL AL REGISTRULUI COMERȚULUI"),
    p(`Oficiul registrului comerțului de pe lângă Tribunalul ${blank(form.court)}`),
    el("h1", {}, "DECLARAȚIE PRIVIND BENEFICIARII REALI"),
    ...kinds.map(([key, label]) => p(`${box(kind === key)} ${label}`)),
    p(`Subsemnatul(a) Nume ${blank(declarant.name)} Prenume ${blank(declarant.first_name)}, posesor al actului de identitate CI, seria ${blank(series, 6)}, nr. ${blank(number, 10)}, CNP ${blank(declarant.tax_code)}, în calitate de reprezentant legal al ${company.name}, având număr de ordine în registrul comerțului ${blank(company.trade_register)}, CUI: ${blank(company.tax_code)}, EUID: ${blank(form.euid)}, declar pe proprie răspundere, în conformitate cu prevederile art. 56 din Legea 129/2019, cu modificările și completările ulterioare, cunoscând dispozițiile prevăzute de art. 326 Cod penal, că beneficiarul/ beneficiarii real/i al/ai persoanei juridice, precum și modalitatea de exercitare a controlului sunt:`),
    ...owners.map(person),
    p("Cetățenii străini vor completa localitatea și țara în care s-au născut."),
    p("Prezenta declarație și copia actului de identitate se depun la registrul comerțului de către:"),
    p(`${box(!proxy)} reprezentantul legal al persoanei juridice`),
    p(`${box(proxy)} împuternicit: Nume ${blank(form.proxy_name)} Prenume ${blank(form.proxy_first_name)}, posesor al actului de identitate ${blank(form.proxy_id)}, CNP ${blank(form.proxy_cnp)}, conform ${blank(form.proxy_document, 40)}`),
    p(`Persoana desemnată pentru comunicări: ${blank(form.contact_name)}, e-mail ${blank(form.contact_email)}, telefon ${blank(form.contact_phone, 12)}`),
    p("Prelucrarea datelor cu caracter personal: Am fost informat cu privire la prelucrarea datelor cu caracter personal efectuată în scopul soluționării prezentei cereri."),
    p("Nume și prenume .................................   Data ..................   Semnătura .................."),
    // Only the counter form is signed before the director of the registry.
    ...(formNumber === "3" ? [p("Prezenta declarație a fost dată în fața mea ............................................ director/înlocuitor al directorului Oficiului Registrului Comerțului de pe lângă Tribunalul ............................"),
      p("Data, ..................   Semnătura, ..................")] : []),
  ];
}

export async function declaration(content) {
  const formNumber = app.declarationForm ?? "3a";
  const data = await book("GET", "/beneficial-declaration");
  const form = el("form", { class: "form" },
    choice("Tipul declarației", "kind", kinds.map(([key, label]) => [key, label.length > 60 ? `${label.slice(0, 57)}...` : label]), "change"),
    ...[["court", "Tribunalul (județul)"], ["euid", "EUID"], ["contact_name", "Persoana pentru comunicări"], ["contact_email", "Email pentru comunicări"], ["contact_phone", "Telefon"],
      ["proxy_name", "Împuternicit: nume (gol: depune reprezentantul)"], ["proxy_first_name", "Împuternicit: prenume"], ["proxy_id", "Împuternicit: act de identitate"], ["proxy_cnp", "Împuternicit: CNP"], ["proxy_document", "Împuternicit: conform (procura, nr., data)"]]
      .map(([key, label]) => field(label, key, data.form[key])));
  const owners = data.owners.map(({ person, details }) => {
    const set = el("fieldset", { "data-owner": person.id }, el("legend", {}, `${person.name} ${person.first_name} (${person.share}%)`),
      field("Data nașterii", "birth_date", details.birth_date ?? "", { type: "date" }),
      field("Locul nașterii (localitate)", "birth_city", details.birth_city),
      field("Județ / sector / țară a nașterii", "birth_region", details.birth_region),
      ...controls.map(([code, label]) => check(`Control: art. 4 alin. (2) ${label}`, `control_${code}`, details.control.includes(code))),
      field("Descriere", "description", details.description));
    form.append(set);
    return set;
  });
  // Law 129/2019 art. 4 (2) a) pct. 1: control by other means than a share over 25%.
  const marked = (data.form.others ?? "").split(" ").filter(Boolean);
  const nameOf = (s) => `${s.name} ${s.first_name} (${s.share}%)`;
  const others = [...data.owners.map((o) => o.person).filter((s) => marked.includes(String(s.id))), ...data.candidates];
  if (others.length) form.append(el("fieldset", {}, el("legend", {}, "Controlează firma prin alte mijloace (vot, convenție, drept de numire), chiar cu cel mult 25%"),
    ...others.map((s) => check(nameOf(s), `other_${s.id}`, marked.includes(String(s.id))))));
  const save = async () => {
    const whole = values(form);
    const general = Object.fromEntries(["court", "euid", "contact_name", "contact_email", "contact_phone", "proxy_name", "proxy_first_name", "proxy_id", "proxy_cnp", "proxy_document"]
      .map((key) => [key, whole[key]]));
    general.others = others.filter((s) => whole[`other_${s.id}`]).map((s) => s.id).join(" ");
    const changed = general.others !== marked.join(" ");
    await book("PUT", "/beneficial-declaration", {
      form: general,
      owners: owners.map((set) => {
        const v = values(set);
        return { shareholder: Number(set.dataset.owner), birth_date: v.birth_date || null, birth_city: v.birth_city, birth_region: v.birth_region,
          control: controls.map(([code]) => code).filter((code) => v[`control_${code}`]), description: v.description };
      }),
    });
    delete form.dataset.dirty;
    // Who was marked or taken off has a part of its own in the form.
    if (changed) await open("shareholders");
    return { kind: whole.kind, data: await book("GET", "/beneficial-declaration") };
  };
  const missing = el("ul", { class: "note" }, ...data.missing.map((line) => el("li", {}, line)));
  form.append(el("div", { class: "bar" },
    button("_Salvez", async () => {
      const { data: saved } = await save();
      missing.replaceChildren(...saved.missing.map((line) => el("li", {}, line)));
      say("Datele declarației au fost salvate");
    }, { class: "main" }),
    button("Generează declarația", async () => {
      const { kind, data: saved } = await save();
      missing.replaceChildren(...saved.missing.map((line) => el("li", {}, line)));
      printSheet(...paper(formNumber, saved, kind));
    })));
  content.replaceChildren(el("h2", {}, titles[formNumber]),
    el("p", { class: "note" }, formNumber === "3a" ? "Se tipărește în PDF, se semnează electronic și se trimite la registrul comerțului." : "Se tipărește și se semnează în fața directorului oficiului registrului comerțului."),
    missing, form);
}
