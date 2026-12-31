// The Intrastat declaration on paper, with what the reference program prints: flow, month and kind of
// declaration, the addresses of the company and of a third party that files for it, the
// totals and the rows as they are declared.
import { table } from "./panel.js";
import { app, book, el, monthTitle, query } from "./ui.js";

const fact = (label, value) => el("span", { class: "fact" }, `${label}: `, el("b", {}, String(value ?? "")));
const block = (...facts) => el("div", { class: "facts-line" }, ...facts);

/** The names of the county and of the locality that the configuration keeps as codes. */
async function placeOf(config) {
  if (config.dtp !== "1") return {};
  const county = (await book("GET", "/counties")).find((c) => String(c.number) === config.dtp_county);
  if (!county) return { county: config.dtp_county, city: config.dtp_locality };
  const found = (await book("GET", `/localities${query({ county: county.code })}`)).find((l) => String(l.siruta) === config.dtp_locality);
  return { county: county.name, city: found?.name ?? config.dtp_locality };
}

/** The declaration of one flow and month. `typed`: what was typed for the month. */
export async function intrastatSheet(flow, month, data, config, typed) {
  const arrivals = flow === "arrivals";
  const rows = data.rows.filter((r) => !r.excluded);
  const total = (key) => rows.reduce((sum, r) => sum + r[key], 0);
  const firm = app.firm;
  const rate = app.settings.vat === "none" ? "" : "RO";
  const third = config.dtp === "1";
  const place = await placeOf(config);
  const kind = !rows.length ? "Nulă" : typed.revised === "1" ? "Rectificativă" : "Nouă";
  const head = ["Nr.", "Cod NC", "Țara de origine", arrivals ? "Țara de expediere" : "Țara de destinație", "Valoare factură (lei)", "Valoare statistică (lei)", "Masă netă (kg)",
    "Unități supl.", "UM supl.", "Natura A", "Natura B", "Livrare", "Transport", "Cod TVA partener", "Nr. doc."];
  const cells = rows.map((r, at) => [at + 1, r.nc_code, r.origin, arrivals ? r.consignment : r.partner_country, r.invoice_value, r.statistical_value, r.net_mass,
    r.supplementary_quantity || "", r.supplementary_unit, r.nature_a, r.nature_b, r.terms, r.mode, r.partner_tax_code, r.number]);
  return el("div", { class: "paper landscape intrastat" },
    el("p", { class: "letter" }, [firm.name, firm.tax_code && `c.f. ${rate}${firm.tax_code}`, firm.trade_register && `r.c. ${firm.trade_register}`].filter(Boolean).join("   ")),
    el("h1", { class: "centred" }, "Declarația statistică Intrastat"),
    el("h2", { class: "centred" }, "privind schimburile de bunuri cu statele membre ale Uniunii Europene"),
    el("p", { class: "centred" }, `${arrivals ? "Introducere" : "Expediere"} - Perioada: ${monthTitle(month)}`),
    el("p", { class: "centred" }, `Tip declarație: ${kind}`),
    block(fact("Nume firmă", firm.name), fact("Cod fiscal", `${rate}${firm.tax_code}`)),
    block(fact("Strada", firm.street || firm.address), fact("Nr.", firm.number), fact("Bl.", firm.block), fact("Sc.", firm.staircase), fact("Ap.", firm.apartment)),
    block(fact("Județ", firm.county), fact("Localitate", firm.city)),
    block(fact("Persoana de contact", [config.contact_last, config.contact_first].filter(Boolean).join(" ")), fact("Funcția", config.contact_position),
      fact("Telefon", config.contact_phone), fact("E-mail", config.contact_email)),
    el("p", { class: "centred" }, `Declarant terț: ${third ? "☒" : "☐"}`),
    ...(third ? [
      block(fact("Nume firmă", config.dtp_name), fact("Cod fiscal", config.dtp_cui)),
      block(fact("Strada", config.dtp_street), fact("Nr.", config.dtp_number), fact("Bl.", config.dtp_block), fact("Sc.", config.dtp_stair), fact("Ap.", config.dtp_apartment)),
      block(fact("Județ", place.county), fact("Localitate", place.city), fact("Cod poștal", config.dtp_postal)),
    ] : []),
    block(fact("Total masă netă (kg)", total("net_mass")), fact("Total valoare factură (lei)", total("invoice_value")), fact("Total valoare statistică (lei)", total("statistical_value"))),
    table(head, cells));
}
