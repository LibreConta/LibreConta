// The window of declaration 112, with the pages and columns of the reference program: what the accountant
// writes over them, the signer, the kind of the return, and the same buttons on every page.
import { declarationButtons } from "./files.js";
import { icon } from "./icons.js";
import { taxOrderWindow } from "./tax-orders.js";
import { app, ask, book, button, choice, el, field, grid, guarded, monthTitle, roDate, say } from "./ui.js";

const groups = [["payer", "Plătitor"], ["insured", "Asigurați"]];
const pages = {
  payer: [["claims", "A. Creanțe fiscale"], ["work", "B. + C.1. Condiții muncă"], ["health", "C.2. Indemnizații sănătate - C.5 CAM"]],
  insured: [["identity", "Date identificare"], ["A", "A. Contracte standard"], ["B", "B. Contracte cu scutiri sau CM"], ["C", "C. Contracte colaborare"], ["D", "D. CM"], ["E", "E - Date privind impozitul"]],
};
const partsOfB = [["B1", "B.1. Contracte beneficiare de scutire"], ["B2", "B.2. CNPAS - Condiții de muncă"], ["B3", "B.3. Indemnizații Asigurări sociale"], ["B4", "B.4. Centralizator"]];

/** The columns of each table: the field of the form and its title. `*` marks a text. */
const contract = (at) => [[`${at}_1`, "Tip asigurat"], [`${at}_2`, "Pensionar"], [`${at}_3`, "Tip contract muncă*"], [`${at}_4`, "Ore normă"], [`${at}_6`, "Ore lucrate"], [`${at}_7`, "Ore suspendate"]];
const columns = {
  identity: ["asigurat", [["cnpAsig", "CNP / NIF*"], ["dataAng", "Data intrare categ. asigurat*"], ["dataSf", "Data ieșire categ. asigurat*"], ["casaSn", "Casa sănătate*"],
    ["asigCI", "Asigurat CCI"], ["asigSO", "Asigurat șomaj"], ["cnpAnt", "CNP / NIF anterior*"], ["numeAnt", "Nume anterior*"], ["prenAnt", "Prenume anterior*"],
    ["asigExc", "Exceptat de la baza minimă"], ["motivExc", "Motivul exceptării"], ["asigScu", "Scutit de impozit"], ["Timp_E3", "Impozit total"]]],
  A: ["asiguratA", [...contract("A"), ["A_8", "Zile lucrate"], ["A_sal1", "Salariu de bază"], ["A_sal2", "Venit brut realizat"], ["A_9", "Bază contr. șomaj"], ["A_11", "Bază CASS"], ["A_12", "CASS"],
    ["A_13", "Bază CAS"], ["A_14", "CAS"], ["A_5", "Bază calcul CAM"], ["A_13S", "Sumă netaxabilă"], ["A_13C", "Câștig brut realizat"], ["A_13P", "Limită CAS"], ["A_14D", "CAS suportată de angajator"],
    ["A_11P", "Limită CASS"], ["A_12D", "CASS suportată de angajator"]]],
  B1: ["asiguratB1", [["B1_1", "Tip asigurat"], ["B1_2", "Pensionar"], ["B1_3", "Tip contract muncă*"], ["B1_4", "Ore normă"], ["B1_6", "Ore lucrate"], ["B1_7", "Ore suspendate"],
    ["B1_8", "Ore șomaj teh. scutite"], ["B1_9", "Zile șomaj teh. scutite"], ["B1_15", "Zile lucrate"], ["B1_sal1", "Salariu de bază"], ["B1_sal2", "Venit brut realizat"], ["B1_10", "Bază contr. șomaj"], ["B1_5", "Bază calcul CAM"]]],
  B2: ["asiguratB2", [["B2_1", "Indicativ condiții"], ["B2_2", "Zile condiții normale"], ["B2_3", "Zile condiții deosebite"], ["B2_4", "Zile condiții speciale"], ["B2_5", "Bază CAS normale"], ["B2_6", "Bază CAS deosebite"],
    ["B2_7", "Bază CAS speciale"], ["B2_5P", "Limită CAS normale"], ["B2_6P", "Limită CAS deosebite"], ["B2_7P", "Limită CAS speciale"], ["B2_5S", "Sumă netaxabilă normale"], ["B2_5C", "Câștig brut normale"]]],
  B3: ["asiguratB3", [["B3_1", "Zile indemn. normale"], ["B3_2", "Zile indemn. deosebite"], ["B3_3", "Zile indemn. speciale"], ["B3_4", "Zile accidente de muncă"], ["B3_8", "Zile suportate din FAAMBP"], ["B3_6", "Zile CM cf. OUG 158"],
    ["B3_7", "Bază CAS indemnizații"], ["B3_9", "Indemn. accidente din FAAMBP"], ["B3_10", "Indemn. accidente de la angajator"], ["B3_11", "Total venit din accidente"], ["B3_12", "Indemn. sănătate de la angajator"], ["B3_13", "Indemn. sănătate din FNUASS"]]],
  B4: ["asiguratB4", [["B4_1", "Zile lucrate"], ["B4_2", "Zile suspendate"], ["B4_3", "Bază contr. șomaj"], ["B4_5", "Bază CASS"], ["B4_6", "CASS"], ["B4_7", "Bază CAS"], ["B4_8", "CAS"], ["B4_14", "Bază calcul CAM"],
    ["B4_7P", "Limită CAS"], ["B4_8D", "CAS suportată de angajator"], ["B4_5P", "Limită CASS"], ["B4_6D", "CASS suportată de angajator"]]],
  C: ["asiguratC", [["C_1", "Tip asigurat"], ["C_2", "Zile"], ["C_3", "Zile CM cf. OUG 158"], ["C_4", "Indemnizație accidente muncă"], ["C_5", "Total zile CM"], ["C_19", "Venit brut realizat"],
    ["C_8", "Bază contribuție sănătate"], ["C_9", "Contribuție sănătate"], ["C_10", "Bază CAS"], ["C_11", "CAS"]]],
  D: ["asiguratD", [["D_1", "Serie CM*"], ["D_2", "Nr. CM*"], ["D_3", "Serie CM inițial*"], ["D_4", "Nr. CM inițial*"], ["D_5", "Data acordării*"], ["D_6", "Data început valabilitate*"], ["D_7", "Data încetare valabilitate*"],
    ["D_8", "CNP copil*"], ["D_9", "Codul indemnizației*"], ["D_10", "Loc prescriere"], ["D_11", "Cod urgență*"], ["D_12", "Cod boală contag.*"], ["D_13", "Nr. aviz medic expert*"], ["D_14", "Zile prest. angajator (lucrătoare)"],
    ["D_15", "Zile prest. FNUASS (lucrătoare)"], ["D_16", "Total zile prestații (lucrătoare)"], ["D_17", "Venituri din ultimele 6 luni"], ["D_18", "Nr. zile din ultimele 6 luni"], ["D_19", "Medie zilnică bază calcul"],
    ["D_20", "Indemn. sănăt. suportată de angajator"], ["D_21", "Indemnizație sănătate din FNUASS"]]],
  E: ["asiguratE3", [["E3_2", "Tip asigurat"], ["E3_8", "Venit brut"], ["E3_9", "Contribuții sociale"], ["E3_10", "Tichete de masă"], ["E3_11", "Nr. pers. întreținere"], ["E3_12", "Deduceri personale"], ["E3_13", "Alte deduceri"],
    ["E3_14", "Venit bază de calcul impozit"], ["E3_15", "Impozit reținut"], ["E3_16", "Suma încasată"]]],
};
const indicators = [["B_cnp", "1. Număr de asigurați șomaj (CNP-uri unice)"], ["B_sanatate", "2. Număr de asigurați concedii și indemnizații"], ["B_pensie", "3. Număr de asigurați care datorează CAS"],
  ["B_brutSalarii", "4. Total fond de salarii brute"], ["B_sal", "5. Număr salariați"]];
const sixth = (row) => [1, 2, 3, 4, 5, 6].map((n) => `C2_${row}${n}`);
const byFund = (row, tail = "") => [`C2_${row}1${tail}`, `C2_${row}2${tail}`, null, `C2_${row}4${tail}`, null, `C2_${row}6${tail}`];
const reasons = [["", ""], ["4", "După anularea rezervei verificării ulterioare, art. 105 alin. (6) lit. a) CPF"], ["5", "Inițială, după anularea rezervei verificării ulterioare, art. 105 alin. (6) lit. b) CPF"],
  ["8", "Hotărâre judecătorească privind condițiile deosebite sau speciale"], ["9", "Urmare a unei notificări de conformare"], ["3-0", "Inițială, urmare a unei inspecții fiscale sau a stabilirii din oficiu"]];

const tabBar = (tabs, active, choose) => el("div", { class: "bar tabs even" }, ...tabs.map(([key, label]) => button(label, () => choose(key), { "aria-pressed": String(key === active) })));

/** `reload` draws the declaration again; `further` are the data that only the file needs. */
export async function d112Screen(slot, payroll, { reload, further = [] }) {
  const [data, { due }, declarant] = await Promise.all([`/payrolls/${payroll.id}/d112-screen`, `/payrolls/${payroll.id}/d112`, "/declarant"].map((path) => book("GET", path)));
  const group = app.d112Group ?? "payer";
  const page = pages[group].some(([key]) => key === app.d112Page) ? app.d112Page : pages[group][0][0];
  const partOfB = app.d112Part ?? "B1";
  const changed = {};
  const signer = {};
  const address = `/payrolls/${payroll.id}/d112-screen`;
  const pending = () => Object.keys(changed).length > 0 || Object.keys(signer).length > 0;
  /** Saves what was typed. True when there was something. */
  const store = async () => {
    const some = pending();
    if (Object.keys(signer).length) await book("PUT", "/declarant", { ...declarant, ...signer });
    if (Object.keys(changed).length) await book("PUT", address, { values: changed });
    for (const typed of [signer, changed]) for (const key of Object.keys(typed)) delete typed[key];
    return some;
  };
  /** Goes to another page. What was typed on this one is kept. */
  const go = (key) => async (value) => {
    await store();
    app[key] = value;
    await reload();
  };

  const input = (path, name, found, label, wide = false) => el("input", {
    value: found?.value ?? "", "aria-label": label, disabled: Boolean(found) && !found.path, placeholder: wide ? "" : "0", class: `${wide ? "wide" : "num"}${found?.typed ? " typed" : ""}`,
    title: found?.typed ? "scris de utilizator" : name, oninput: (e) => { changed[found?.path || `${path}@${name}`] = e.target.value.trim(); },
  });
  const cell = (element, name, label, wide) => {
    if (!element || !name) return "";
    return input(element.path, name, element.fields.find((f) => f.name === name), label, wide);
  };

  /** Every insured person with an element of this kind, one row for each. */
  const people = (kind) => {
    const [name, list] = columns[kind];
    const rows = data.people.flatMap((p) => p.elements.filter((e) => e.name === name).map((element) => ({ p, element })));
    const of = (person, key) => person.elements[0].fields.find((f) => f.name === key)?.value ?? "";
    return grid([{ title: "Nume", show: (r) => of(r.p, "numeAsig") }, { title: "Prenume", show: (r) => of(r.p, "prenAsig") },
      ...list.map(([key, title]) => {
        const wide = title.endsWith("*");
        const label = title.replace("*", "");
        return { title: label, num: !wide, show: (r) => cell(r.element, key, `${label} ${r.p.name}`, wide) };
      })], rows);
  };
  /** The fields that the reference program does not show, with their names in the form. */
  const others = (elements, shown = []) => {
    const left = elements.map((e) => ({ e, fields: e.fields.filter((f) => !shown.includes(f.name)) })).filter((x) => x.fields.length);
    if (!left.length) return [];
    return [el("details", {}, el("summary", {}, "Alte câmpuri ale formularului"), el("div", { class: "form d112" }, ...left.map(({ e, fields }) => el("fieldset", {}, el("legend", {}, e.owner ? `${e.owner}: ${e.title}` : e.title),
      ...fields.map((f) => el("label", {}, f.label, input(e.path, f.name, f, `${e.owner ?? ""} ${f.label}`))))))) ];
  };
  const employer = (name) => data.employer.find((e) => e.name === name);
  const lines = (title, heads, rows) => el("div", {}, el("h3", {}, title), el("table", { class: "d112-lines" }, el("thead", {}, el("tr", {}, el("th", {}), ...heads.map((h) => el("th", {}, h)))),
    el("tbody", {}, ...rows.map(([label, element, names]) => el("tr", {}, el("th", {}, label), ...names.map((name, at) => el("td", {}, name ? (element ? cell(element, name, `${label} ${heads[at] ?? ""}`.trim()) : "0") : "")))))));

  const content = el("div", { class: "d112-page" });
  let taken = data.claims.filter((c) => c.fields.some((f) => f.name === "A_datorat" && f.value !== "0")).map((c) => c.code);
  if (group === "payer" && page === "claims") {
    const kindIs = (kind) => data.kind === kind;
    const kindOf = (label, rectifying, kind, on) => el("label", { class: "check" }, el("input", { type: "checkbox", checked: on, onchange: guarded(async (e) => {
      await store();
      await book("PUT", address, { values: e.target.checked ? { rectifying, kind } : { rectifying: "0", kind: "" } });
      await reload();
    }) }), label);
    const reason = choice("Alt caz", "reason", reasons, kindIs(3) && !data.rectifying ? "3-0" : String(data.kind));
    reason.addEventListener("change", guarded(async (e) => {
      const kind = e.target.value;
      await store();
      await book("PUT", address, { values: kind === "3-0" ? { rectifying: "0", kind: "3" } : { rectifying: kind && kind !== "5" ? "1" : "0", kind } });
      await reload();
    }));
    const names = [["last_name", "Numele"], ["first_name", "Prenumele"], ["function", "Funcția"]].map(([key, label]) => field(label, key, declarant[key] ?? "", { oninput: (e) => { signer[key] = e.target.value.trim(); } }));
    const amounts = [["A_datorat", "Datorat"], ["A_deductibil", "Deductibil"], ["A_scutit", "Scutit / Exceptat"]];
    const of = (claim, name) => claim.fields.find((f) => f.name === name);
    content.append(el("div", { class: "d112-head" },
      el("div", {}, kindOf("Declarație rectificativă", "1", "", data.rectifying && data.kind === 0),
        kindOf("Declarație rectificativă ca urmare a unor hotărâri judecătorești definitive și irevocabile", "1", "2", kindIs(2)),
        kindOf("Declarație rectificativă ca urmare a unei inspecții fiscale", "1", "3", kindIs(3) && data.rectifying), reason),
      el("fieldset", { class: "form" }, el("legend", {}, "Reprezentant"), ...names)),
    grid([{ title: "Cod", num: true, show: (c) => c.position || "" }, { title: "Denumire creanțe fiscale din impozit pe venitul din salarii și contribuții sociale", show: (c) => `${c.code} - ${c.name}` },
      ...amounts.map(([name, title]) => ({ title, num: true, show: (c) => input("", name, of(c, name), `${title} ${c.code}`) })),
      { title: "Scadența", show: () => roDate(due) },
      { title: "Preluat", box: true, show: (c) => el("input", { type: "checkbox", "aria-label": `Preluat ${c.code}`, checked: taken.includes(c.code), onchange: (e) => { taken = e.target.checked ? [...taken, c.code] : taken.filter((x) => x !== c.code); } }) }],
    data.claims, { rowClass: (c) => (of(c, "A_datorat")?.value !== "0" ? "filled" : "") }));
  } else if (group === "payer" && page === "work") {
    const c1 = employer("angajatorC1");
    const b = employer("angajatorB");
    content.append(lines("B. Indicatori statistici", [""], indicators.map(([name, label]) => [label, b, [name]])),
      lines("C.1. Condiții de muncă", ["Venituri realizate", "Total bază de calcul a contr. BASS aferentă ind. cf. OUG 158/2005", "Scutiri angajator", "Contribuție CAS - angajator"],
        [["1. normale", c1, ["C1_11", "C1_12", "C1_13", null]], ["2. deosebite", c1, ["C1_21", "C1_22", "C1_23", null]], ["3. speciale", c1, ["C1_31", "C1_32", "C1_33", null]], ["4. Total", c1, ["C1_T1", "C1_T2", "C1_T", "C1_T3"]]]),
      lines("", [""], [["5. Bază calcul punctaj șomaj tehnic beneficiar de scutire", c1, ["C1_5"]], ["6. Total sumă de recuperat de angajator de la FAAMBP, aferentă lunii de raportare", c1, ["C1_7"]]]),
      ...others([employer("angajator")].filter(Boolean)));
  } else if (group === "payer") {
    const [c2, c3, c4] = ["angajatorC2", "angajatorC3", "angajatorC4"].map(employer);
    content.append(lines("C.2. Indemnizații sănătate (conform OUG 158/2005)", ["Număr cazuri", "Nr. total zile prestații", "Nr. total zile prestații angajator", "Total zile prestații FNUASS", "Sume suportate de angajator", "Sume din FNUASS pt. concedii și indemnizații"],
      [["1. Indemnizație pentru incapacitate temporară de muncă", c2, sixth(1)], ["2. Prevenire îmbolnăviri", c2, sixth(2)], ["3. Sarcină și lăuzie", c2, byFund(3)], ["4. Îngrijire copil bolnav", c2, byFund(4)],
        ["4.1 Îngrijire pacient cu afecțiuni oncologice", c2, byFund(4, "a")], ["5. Indemnizație de risc maternal", c2, byFund(5)]]),
    lines("", [""], [["7. Total cuantum prestații de suportat din bugetul FNUASS pentru concedii și indemnizații", c2, ["C2_10"]], ["8. Total sumă de recuperat de la FNUASS pt. concedii și indemnizații", c2, ["C2_140"]]]),
    lines("C.3. Indemnizații pentru accidente de muncă și boli profesionale", ["Număr cazuri", "Zile prestații", "Suma totală accid. muncă", "Suma suportată din FAAMBP"],
      [["1. Incapacitate temporară de muncă", 1], ["2. Trecerea temporară la alt loc de muncă", 2], ["3. Reducerea timpului de muncă", 3], ["4. Cursuri de calificare și reconversie profesională", 4]].map(([label, n]) => [label, c3, [1, 2, 3, 4].map((x) => `C3_${n}${x}`)])),
    lines("C.4. Contribuția asiguratorie pentru muncă", ["Baza de calcul", "Suma CAM"], [["", c4, ["C4_baza", "C4_ct"]]]),
    ...others(data.employer.filter((e) => /^angajator[DEF]/.test(e.name))));
  } else if (page === "B") {
    content.append(tabBar(partsOfB, partOfB, go("d112Part")), people(partOfB));
  } else {
    content.append(people(page));
    const kinds = { identity: ["coAsigurati", "asiguratE4"], E: ["asiguratE1", "asiguratE2"] }[page] ?? [];
    const more = data.people.flatMap((p) => p.elements.filter((e) => kinds.includes(e.name) || (page === "E" && e.name === "asiguratE3")).map((e) => ({ ...e, owner: p.name })));
    content.append(...others(more, columns.E[1].map(([key]) => key)));
  }

  const make = async () => {
    const typed = await store();
    const file = await book("POST", `/payrolls/${payroll.id}/declaration/xml`);
    if (typed) await reload();
    return file;
  };
  const leave = button("Ieșire", () => slot.replaceChildren(), { class: "exit", "data-key": "r" });
  leave.prepend(icon("exit"));
  slot.replaceChildren(el("h2", {}, `Declarația unică 112, ${monthTitle(data.month)}${data.typed ? `: ${data.typed} valori scrise de dvs.` : ""}`),
    ...data.problems.map((p) => el("p", { class: "bad" }, p)),
    tabBar(groups, group, go("d112Group")), tabBar(pages[group], page, go("d112Page")), content, ...further,
    // The window has its own button to leave, so the frame adds none.
    el("div", { class: "bar closing d112-foot" },
      button("Actualizare date", async () => {
        if ((data.typed || pending()) && !(await ask("Renunțați la valorile scrise de dvs.?"))) return;
        await book("DELETE", address);
        await reload();
        say("Datele au fost actualizate");
      }),
      ...declarationButtons(make, { pdfFirst: true, form: async () => {
        if (await store()) await reload();
        return [`/payrolls/${payroll.id}/declaration/form`];
      } }),
      button("OP-FV...", async () => {
        const { claims } = (await store()) ? await book("GET", address) : data;
        const lines = claims.filter((c) => taken.includes(c.code)).map((c) => ({ code: c.code, amount: c.fields.find((f) => f.name === "A_plata").value }));
        await taxOrderWindow("112", data.month, lines.filter((l) => l.amount !== "0"));
      }),
      button("Salvez modificările", async () => {
        if (!(await store())) return say("Nu ați modificat nimic", true);
        await reload();
        say("Modificările au fost salvate");
      }),
      leave));
}
