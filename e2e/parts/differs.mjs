// The screens that differed from the reference program: their lists, columns and defaults.
import assert from "node:assert/strict";

export default async function differs({ page, screen, go, title, row, fill, click, said, settled, asks, asked, shot }) {
  const open = async (menu, item, heading = item) => {
    await go(menu, item);
    await title(heading);
  };
  const period = (from, to) => page.evaluate(async (value) => Object.assign((await import("/ui.js")).app, value), { from, to });
  /** The grid that has all of these column headings. */
  const gridWith = (...headings) => headings.reduce((found, h) => found.filter({ has: page.locator(`th:text-is("${h}")`) }), screen.locator("table")).first();
  const headings = async (table) => (await table.locator("thead th").allTextContents()).map((t) => t.replaceAll("\u00a0", " ").replace(/[▲▼]/g, "").trim());
  /** The headings stand in this order, with nothing of the list missing. */
  const ordered = async (table, wanted) => {
    await table.waitFor();
    assert.deepEqual((await headings(table)).filter((h) => wanted.includes(h)), wanted);
  };
  const options = (name, root = screen) => root.locator(`[name="${name}"] option`).allTextContents();

  // Contracts: the table "Rate" has the columns of the reference program and a rate that is not invoiced goes.
  await open("Diverse", "Contracte");
  await click("Contracte");
  await row("C1").click();
  await screen.locator("h2", { hasText: "Rate" }).waitFor();
  const rates = gridWith("Zile pen.");
  await ordered(rates, ["Tip", "Luna", "An", "Valoare", "Data", "Scadența", "Nr. factură", "Valoare facturată", "Zile pen.", "Valoare pen.", "Încasat", "Informații suplimentare"]);
  const before = await rates.locator("tbody tr").count();
  await rates.locator("tbody tr").last().click();
  await asks(() => click("Șterg rata selectată"));
  asked(/Ștergeți rata/);
  await page.waitForFunction((n) => [...document.querySelectorAll("#screen table")].some((t) => t.textContent.includes("Zile pen.") && t.querySelectorAll("tbody tr").length === n - 1), before);
  await click("Generare facturi");
  await screen.locator('[name="month"]').fill("2026-05");
  await click("Actualizare");
  const ticks = screen.getByRole("checkbox", { name: /^Preluat C1/ });
  await ticks.first().waitFor();
  assert.equal(await ticks.first().isChecked(), true, "an instalment starts ticked");
  await click("Contracte");

  // A new sale: no type D, a number that follows the type, one receipt for a receipt sale.
  await open("Operații", "Ieșiri");
  await click("Adaug");
  const types = await options("type", screen.locator(".form").first());
  assert.ok(types.includes("B - Bon de casă") && !types.some((t) => t.startsWith("D - ")), types.join("; "));
  await screen.locator('.form [name="date"]').fill("2026-03-20");
  await settled();
  const number = screen.locator('.form [name="number"]');
  const invoice = await number.inputValue();
  assert.notEqual(invoice, "", "an invoice has a number proposed");
  await screen.locator('.form [name="type"]').selectOption("B");
  await settled();
  assert.equal(await screen.locator('.form [name="receipts"]').inputValue(), "1");
  assert.notEqual(await number.inputValue(), invoice, "receipts are numbered apart");
  await screen.locator('.form [name="type"]').selectOption("A");
  await settled();
  assert.equal(await number.inputValue(), "", "a delivery note has none");
  await click("Renunț");

  // The discount window starts with the value the discount is given on.
  await period("2026-03-01", "2026-03-31");
  await open("Operații", "Intrări");
  await click("Adaug");
  await fill({ number: "DIF-1" });
  await screen.locator('.form [name="partner"]').selectOption({ index: 1 });
  await fill({ date: "2026-03-20" });
  await click("Salvez");
  await said("Documentul DIF-1 a fost salvat");
  await click("Discount");
  await screen.locator("h2", { hasText: "Repartizare discount" }).waitFor();
  assert.deepEqual(await options("on"), ["Valoare actuală", "Total actual (valoare + TVA)", "Valoare finală", "Total final (valoare + TVA)"]);
  await click("Renunț");
  await asks(() => click("Șterg"));
  asked(/Ștergeți documentul DIF-1/);
  await screen.locator("tbody tr", { hasText: "DIF-1" }).waitFor({ state: "detached" });

  // Orders and their status screen.
  await open("Diverse", "Comenzi");
  await ordered(screen.locator("table").first(), ["Tip comandă", "Nr. comandă", "Data", "Cod", "Partener", "Valuta", "Valoare", "Total", "TVA", "Data livrării", "Data închiderii", "Consumuri", "Informații suplimentare"]);
  await open("Diverse", "Situație comenzi");
  await ordered(screen.locator("table").first(), ["Data", "Nr. doc.", "Tip", "Denumire articol", "Cod", "UM", "Gestiune", "Cantitate", "Preț unitar", "Valoare", "Data livrării", "Data înch.", "Zile întârziere", "Nr. factură"]);
  await row("MONTAJ").waitFor();
  await screen.locator('[name="name"]').selectOption("MONTAJ");
  await settled();
  assert.equal(await screen.locator("table tbody tr:not(.total)").count(), 1);
  await screen.locator('[name="name"]').selectOption("");
  await settled();
  await shot("situatie-comenzi");

  // The reports have the lists of the reference program; a list shows when its data has something to choose.
  await open("Situații", "Situație aprovizionări");
  for (const name of ["kind", "partner", "validated", "unit", "account"]) await screen.locator(`.bar [name="${name}"]`).waitFor();
  assert.deepEqual(await options("validated"), ["Validate și nevalidate", "Validate", "Nevalidate"]);
  await open("Situații", "Situație obiecte inventar");
  await screen.locator('.bar [name="validated"]').waitFor();
  await open("Situații", "Situație producție");
  await screen.getByRole("checkbox", { name: "Afișează numai consumurile aferente produsului selectat" }).waitFor();
  await open("Situații", "Situație stocuri");
  await screen.locator('.bar [name="unit"]').waitFor();
  await ordered(screen.locator("table").first(), ["Stoc final", "Comenzi intrări", "Comenzi ieșiri", "Disponibil", "Preț mediu"]);

  // Vehicles and a trip with its times.
  await open("Diverse", "Mașini");
  await ordered(screen.locator("table").first(), ["Număr înmatriculare", "Model", "Categorie", "Carburant", "Asigurare oblig.", "Casco", "ITP", "Revizie", "Rovignetă", "Alte asigurări", "Licență", "Tahograf", "Impozit"]);
  await screen.locator("table tbody tr").first().click();
  await click("Foi de parcurs");
  await click("Adaug foaie");
  await fill({ date: "2026-03-20", departure: "2026-03-20T08:00", arrival: "2026-03-20T12:30", value: "50" });
  await screen.locator('[name="route"]').fill("Cluj - Turda - 35");
  await click("Salvez");
  await said("Foaia de parcurs a fost salvată");
  const trips = gridWith("Origine");
  await ordered(trips, ["Șofer", "Traseu", "Data și ora plecării", "Data și ora sosirii", "Origine", "Destinație", "Distanța (KM)", "Consum (L)", "Valoare", "Norma"]);
  await trips.locator("tbody tr", { hasText: "20.03.2026 12:30" }).click();
  await asks(() => click("Șterg foaia"));
  asked(/Ștergeți foaia de parcurs/);
  await click("Asigurări / Revizii");

  // The depreciation plan is numbered.
  await open("Operații", "Imobilizări");
  await click("Modernizări / Reevaluări / Suspendări / Casări / Vânzări / Plan amortizare");
  await click("Plan pe societate");
  const plan = gridWith("Luna / An");
  await ordered(plan, ["Nr.", "Luna / An", "Amortizare"]);
  await click("Lista imobilizărilor");

  // Intrastat: the month before that of a new record and the yearly figures of two years.
  await page.evaluate(async () => { delete (await import("/ui.js")).app.intrastat; });
  await open("Diverse", "Declarația Intrastat");
  const now = new Date(`${await page.evaluate(async () => (await import("/ui.js")).newDate())}T12:00`);
  const last = new Date(now.getFullYear(), now.getMonth() - 1, 1);
  assert.equal(await screen.locator('[name="month"]').inputValue(), `${last.getFullYear()}-${String(last.getMonth() + 1).padStart(2, "0")}`);
  for (const year of [last.getFullYear() - 1, last.getFullYear()]) await screen.locator("p", { hasText: new RegExp(`Introduceri intra-UE \\(estimativ, fără TVA\\):.*${year}: \\d+ lei`) }).waitFor();

  // Packaging report.
  await open("Situații", "Situație ambalaje SGR", "Situație ambalaje SGR");
  await ordered(screen.locator("table").first(), ["Denumire ambalaj", "Cod", "UM", "Tip material", "Greutate (kg)", "Volum (ml)", "Stoc inițial", "Cant. intrată", "Cant. ieșită", "Stoc final", "Preț", "Sold inițial", "Val. intrată", "Val. ieșită", "Sold final"]);

  // Settings of the company: twelve fields of the fiscal address, the operations of D700.
  await open("Administrare", "Informații generale");
  for (const name of ["fiscal_city", "fiscal_county", "fiscal_sector", "fiscal_street", "fiscal_number", "fiscal_postal_code", "fiscal_block", "fiscal_staircase", "fiscal_floor", "fiscal_apartment", "fiscal_phone", "fiscal_email"]) await screen.locator(`[name="${name}"]`).waitFor();
  await click("Deschid operațiunile D700, impozit și TVA");
  for (const name of ["Adaug", "Modific", "Șterg"]) await screen.getByRole("button", { name, exact: true }).waitFor();
  await click("Renunț");
  await open("Administrare", "Configurare societăți");
  await row("Exemplu SRL").click();
  await click("Modific");
  for (const name of ["street", "number", "block", "staircase", "floor", "apartment"]) await screen.locator(`.form [name="${name}"]`).waitFor();
  await click("Renunț");

  // Options of the explanations and of the branch index.
  await open("Administrare", "Setări diverse");
  for (const name of ["partner_in_explanation", "item_in_explanation", "partner_in_explanation_out", "item_in_explanation_out", "branch_suppliers", "branch_customers", "branch_warehouses", "branch_items"]) await screen.locator(`[name="${name}"]`).waitFor();

  // One tick for each of the 18 documents.
  await open("Administrare", "Numere și serii");
  assert.equal(await screen.getByRole("checkbox", { name: /^În decizie: / }).count(), 18);
  await screen.locator("th", { hasText: "Mod numerotare" }).waitFor();

  // The 13 permanent alerts with their terms.
  await open("Ajutor", "Memento");
  assert.equal(await screen.getByRole("checkbox", { name: /^Activă: / }).count(), 13);
  assert.equal(await screen.getByLabel("Termen în luna statements").inputValue(), "4");
  await screen.locator("th", { hasText: "Pregătit" }).waitFor();
  await shot("alerte-permanente");

  // A delivery address of a customer has a phone and an email.
  await page.keyboard.press("F12");
  await title("Clienți");
  await row("Client Test SRL").click();
  await click("Modific");
  await click("Adresă nouă");
  for (const label of ["Telefon livrare", "Email livrare"]) await screen.getByLabel(label).waitFor();
  await click("Renunț");

  // The turnover of the closing screen says which rate the euro needs.
  await open("Operații", "Închidere lună", "Închidere lună");
  await screen.locator("p", { hasText: /Cifra de afaceri: .*(EUR\)|cursul din \d\d\.\d\d\.\d{4})/ }).waitFor();

  await period("2026-01-01", "2026-03-31");
}
