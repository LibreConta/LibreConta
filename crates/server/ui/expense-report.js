// "Decont de cheltuieli": as in the reference program the period is asked first. The report names the holder of
// the advance and his trip, says what he got, spent and gave back, has the boxes of those who
// check it and lists the papers.
import { panel, printSheet, table } from "./panel.js";
import { app, book, el, field, iso, money, query, roDate, short, today, newDate } from "./ui.js";

const dots = (text, length = 30) => text || ".".repeat(length);
const lei = (value) => `${money(value)} lei`;
/** An amount without its sign, for a sentence that says which way it goes. */
const unsigned = (value) => value.replace(/^-/, "");
const fact = (label, value) => el("div", {}, `${label}: `, el("b", {}, value));

function sheet(report, typed, currencies) {
  const f = app.firm;
  const left = Number(report.left);
  const head = [f.name, f.tax_code && `c.f. ${app.settings.vat === "none" ? "" : "RO"}${f.tax_code}`, f.trade_register && `r.c. ${f.trade_register}`].filter(Boolean).join("   ");
  const inCurrency = (entry) => {
    const fx = currencies?.lines.get(entry);
    return fx ? `${money(fx.amount)} ${fx.currency}` : "";
  };
  const papers = table(["Nr. crt.", "Felul actului și emitentul", "Nr. și data actului", "Suma", "Cont corespondent", ...(currencies ? ["Suma în valută"] : [])],
    [...report.lines.map((l, at) => [at + 1, l.explanation, `${l.number} / ${roDate(l.date)}`, money(l.amount), l.account, ...(currencies ? [inCurrency(l.entry)] : [])]),
      ["", el("b", {}, "TOTAL"), "", el("b", {}, money(report.spent)), "", ...(currencies ? [""] : [])]]);
  const signed = (title, who) => el("div", {}, el("p", {}, title), el("p", { class: "who" }, who));
  return el("div", { class: "paper expense" },
    el("p", { class: "letter" }, head),
    el("h1", {}, `Decont de cheltuieli înregistrat la nr. ${dots(typed.number, 16)}`),
    el("p", {}, `Subsemnatul ${dots(typed.holder, 46)}, având funcția ${dots(typed.function)}, depun actele din borderoul de mai jos pentru justificarea avansului primit la data de ${report.advance_date ? roDate(report.advance_date) : "....."}, în baza ordinului de deplasare nr. ${dots(typed.order, 14)}.`),
    el("div", { class: "two" },
      el("div", {}, fact("Data și ora plecării", dots(typed.departure, 16)), fact("Data și ora sosirii", dots(typed.arrival, 16))),
      el("div", { class: "amounts" }, fact("Avans primit la plecare", lei(report.at_departure)), fact("Avans primit în timpul deplasării", lei(report.during)),
        fact("Total avans", lei((Number(report.at_departure) + Number(report.during)).toFixed(2))), fact("Cheltuieli conform borderoului", lei(report.spent)),
        Number(report.differences) ? fact("Diferențe de curs", lei(report.differences)) : null)),
    currencies ? el("p", {}, `Sold în valută la începutul perioadei: ${currencies.opening}; la sfârșit: ${currencies.closing}`) : null,
    el("p", {}, left > 0 ? "Diferență de restituit: " : left < 0 ? "Diferență de primit: " : "Diferență: ", el("b", {}, lei(unsigned(report.left)))),
    el("p", {}, Number(report.returned) ? `S-a depus chitanța cu nr. ${report.returns.join(", ") || "....."}, în sumă de ${lei(report.returned)}.` : `S-a depus chitanța cu nr. ${dots("", 40)}`),
    el("p", {}, "Semnătura titularului,"),
    el("div", { class: "certify" },
      signed("Se certifică îndeplinirea scopului delegației.", "Șef compartiment"),
      signed(`Verificat și găsit în regulă pentru suma de ${lei(report.spent)} (${report.spent_words}). Majorări ${dots("", 14)} lei (${dots("", 24)}).`, "Serviciul financiar"),
      signed("Vizat", "Contabil șef")),
    el("h2", { class: "centred" }, "Borderoul actelor justificative de cheltuieli"),
    papers,
    el("p", {}, `Adică: ${report.spent_words}`),
    el("p", {}, "Semnătura,"));
}

/** What was carried in each currency at a balance of a day. */
const balance = (day, key) => day?.currencies.map((c) => `${money(c[key])} ${c.currency}`).join("; ") || "0.00";

/** The question of the period and of the traveller, then the print. `day`: that of the line
 * in front, whose month is proposed; `foreign`: the register is in currency. */
export function expenseDialog(holder, account, day, foreign) {
  const month = (day || newDate()).slice(0, 7);
  const last = new Date(Number(month.slice(0, 4)), Number(month.slice(5)), 0);
  const span = { from: `${month}-01`, to: iso(last) };
  const name = app.accounts.find((a) => a.symbol === account)?.name ?? "";
  // The trip is proposed to last the period, and follows it until something else is typed.
  const follows = (target, value) => {
    const input = form.querySelector(`[name=${target}]`);
    if (input.value === input.defaultValue) input.value = input.defaultValue = roDate(value);
  };
  const form = panel(holder, "Decont de cheltuieli", [
    field("De la", "from", span.from, { type: "date", required: true, onchange: (e) => e.target.value && follows("departure", e.target.value) }),
    field("Până la", "to", span.to, { type: "date", required: true, onchange: (e) => e.target.value && follows("arrival", e.target.value) }),
    field("Nr. decont", "number"), field("Subsemnatul", "holder", name), field("Funcția", "function"), field("Ordin de deplasare nr.", "order"),
    field("Data și ora plecării", "departure", roDate(span.from)), field("Data și ora sosirii", "arrival", roDate(span.to)),
  ], async (v) => {
    const wanted = query({ account, from: v.from, to: v.to });
    const [report, register] = await Promise.all([book("GET", `/print/expense-report${wanted}`), foreign ? book("GET", `/fx/register${wanted}`) : null]);
    const currencies = register && {
      lines: new Map(register.lines.filter((l) => l.fx).map((l) => [l.id, { amount: short(l.fx.amount, 2), currency: l.fx.currency }])),
      opening: balance(register.days[0], register.days[0] && !register.lines.some((l) => l.date === register.days[0].date) ? "closing" : "opening"),
      closing: balance(register.days.at(-1), "closing"),
    };
    printSheet(sheet(report, v, currencies));
  }, "_Tipărire");
}
