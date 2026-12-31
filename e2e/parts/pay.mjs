// Payroll with the other persons in one note, the figures of a line, the free salary
// calculator, the ledger on one account, the column Auto, a loss and declaration 205.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

export default async function pay({ page, screen, go, title, row, fill, click, said, cellOf, shot, settled, asks, asked }) {
  const api = (method, path, body) => page.evaluate(async ([m, p, b]) => {
    const { call } = await import("/ui.js");
    return call(m, p, b ?? undefined);
  }, [method, path, body]);
  const firm = await api("POST", "", {
    name: "Proba salarii", tax_code: "98765438", county: "Cluj", city: "Cluj-Napoca", address: "Str. Memorandumului nr. 1", trade_register: "J12/100/2025", caen: "6201",
  });
  const book = (path) => `/${firm.code}${path}`;
  await api("POST", book("/opening/validation"), { month: "2026-01" });
  const person = { hired: "2026-02-01", health_house: "CJ" };
  await api("POST", book("/employees"), { ...person, name: "POPESCU", first_name: "ION", cnp: "1960101410019", salary: "4050.00", contract_number: "1" });
  await api("POST", book("/employees"), { ...person, name: "ZILIER", first_name: "DAN", cnp: "1850315120011", salary: "1000.00", contract_number: "2",
    contract: "day_labourer", main_job: false });
  await api("POST", book("/payrolls"), { month: "2026-02" });
  await api("POST", book("/income-payrolls"), { month: "2026-02" });

  const openFirm = async () => {
    await go("Administrare", "Configurare societăți");
    await title("Configurare societăți");
    await row("Proba salarii").click();
    await click("Lucrez cu societatea selectată");
    await title("Articole contabile");
    await page.evaluate(async () => Object.assign((await import("/ui.js")).app, { from: "2026-02-01", to: "2026-02-28" }));
  };
  await openFirm();
  const lines = () => screen.locator(".grid").last();
  const ofLine = (heading) => cellOf(heading, "POPESCU", lines());

  // The head counts the other persons of the month; one validation books both.
  await go("Operații", "State salarii");
  await title("State salarii");
  await row("POPESCU").waitFor();
  assert.equal(await cellOf("Chelt. cu salariile", "Februarie"), "5 050.00");
  await row("POPESCU").click();
  await click("Detalii");
  await screen.locator('.form [name="overtime_1"]').fill("10");
  await screen.locator('.form [name="overtime_1_percent"]').fill("75");
  await click("Salvez");
  await said("Linia a fost salvată");
  await settled();
  assert.equal(await ofLine("Sporuri"), "190.00");
  await row("POPESCU").click();
  await click("Detalii");
  assert.equal(await screen.locator('[aria-label="Sumă Ore suplimentare 1"]').textContent(), "190.00");
  await shot("stat-ore");
  await click("Renunț");
  await click("Validez");
  await said("Statul a fost validat");
  await click("N.C.");
  await row("Ch. - dr. de autor").waitFor();
  const note = await screen.locator(".grid", { hasText: "Ch. - dr. de autor" }).first().locator("tbody tr").allTextContents();
  assert.match(note.filter((t) => !t.startsWith("Total")).at(-1), /CAM/, "CAM closes the note");
  await click("Închid");
  await click("Zilieri / Drepturi de autor / Arendă / Sportivi");
  await title("Zilieri, drepturi de autor");
  assert.equal(await screen.getByRole("button", { name: "Validez", exact: true }).isDisabled(), true, "the statement went with the payroll");

  // The column Auto of the register.
  await go("Situații", "Registru jurnal");
  await title("Registru jurnal");
  assert.equal(await cellOf("Automat", "Cheltuieli cu salariile"), "X");

  // One account with its two sides, then every account for printing.
  await go("Situații", "Carte mare");
  await title("Cartea Mare");
  await screen.locator('.bar [name="account"]').selectOption("421");
  await screen.locator(".boxes", { hasText: "Sold final creditor" }).waitFor();
  await screen.locator(".boxes", { hasText: "Rulaj debitor" }).waitFor();
  assert.deepEqual(await screen.locator(".pair h2").allTextContents(), ["Debit", "Credit"], "one account at a time");
  await shot("cartea-mare-cont");
  await click("Tipărire pentru toate conturile");
  await title("Cartea Mare, toate conturile");
  assert.ok((await screen.locator("section").count()) > 3, "a section for each account");
  await click("Înapoi");
  await title("Cartea Mare");

  // The free salary calculator.
  await go("Fișiere", "Salariați");
  await title("Salariați");
  await click("Simulare calcul salariu");
  await title("Simulare calcul salariu");
  const shows = (label, value) => screen.locator(`td[aria-label="${label} lei"]`, { hasText: value }).waitFor();
  // An employee who is selected in the list would bring its own deduction.
  await screen.locator('[name="employee"]').selectOption("");
  await screen.locator('[name="month"]').fill("2026-12");
  await screen.locator('[name="rate"]').fill("5");
  await screen.locator('[name="persons"]').selectOption("0");
  await screen.locator('[name="gross-lei"]').fill("5000");
  await shows("Impozit (10%)", "269.00");
  await shows("Total general", "5\u00a0113.00");
  assert.equal(await screen.locator('[name="net-lei"]').inputValue(), "2981.00");
  assert.equal(await screen.locator('[name="gross-eur"]').inputValue(), "1000.00");
  await screen.locator('[name="net-lei"]').fill("3000");
  await shows("Impozit (10%)", "273.00");
  assert.equal(await screen.locator('[name="gross-lei"]').inputValue(), "5036.00");
  await shot("simulare-salariu");

  // A loss shows a negative tax and books nothing. The payroll is undone first.
  const payroll = (await api("GET", book("/payrolls")))[0];
  await api("POST", book(`/payrolls/${payroll.id}/devalidation`), {});
  await api("PUT", book("/tax/settings"), { regime: "profit", micro_rate: 1, since: null });
  for (const [debit, credit, amount] of [["4111", "704", "1000.00"], ["628", "401", "1458.32"]]) {
    await api("POST", book("/entries"), { date: "2026-01-15", document: "1", debit, credit, amount, explanation: "", kind: "" });
  }
  for (const _ of ["January", "February"]) {
    for (const step of ["vat", "result", "month"]) await api("POST", book(`/closing/${step}`), {});
  }
  // With two months closed, opening the company proposes a backup.
  await asks(openFirm);
  asked(/ultima salvare/);
  await go("Operații", "Închidere lună");
  // Only the page of the tax that the company pays is open.
  assert.equal(await screen.getByRole("button", { name: "Impozit pe venit", exact: true }).isDisabled(), true);
  await click("Impozit pe profit");
  assert.equal(await screen.locator('output[name="tax"]').textContent(), "-73.33");
  // The other parts expect the closing screen on its first tab.
  await click("Închidere lună");
  await screen.getByRole("button", { name: "Închidere lună", exact: true, pressed: true }).waitFor();

  // Declaration 205: last year is proposed, totals by kind, and the rectifying return.
  const { settings } = await api("GET", book("/payroll-settings"));
  await api("PUT", book("/payroll-settings"), { ...settings, representative: { name: "Popescu", first_name: "Ion", function: "Administrator" } });
  await go("Diverse", "Declarația 205, 101, 710");
  await title("Declarații anuale și ordine de plată");
  // The screen opens on the page that was used last.
  await click("Declarația 205");
  assert.equal(await screen.locator('[name="year"]').inputValue(), "2025");
  // Every kind of income has its line, and the persons shown are those of the chosen one.
  const natures = screen.locator(".natures");
  assert.equal(await natures.locator("tbody tr").count(), 13);
  const nature = (text) => natures.locator("tbody tr", { hasText: text }).click();
  await nature("08. Venituri din dividende");
  await click("Adaug");
  await fill({ name: "Ionescu Ana", cnp: "1960101410019", base: "1000", tax: "160", distributed: "1000", paid: "1000" });
  await click("Salvez");
  await row("Ionescu Ana").waitFor();
  assert.equal(await cellOf("Nr. persoane", "08. Venituri din dividende"), "1");
  assert.equal(await cellOf("Total impozit reținut", "08. Venituri din dividende"), "160.00");
  const persons = screen.locator(".grid").nth(1);
  assert.equal(await cellOf("Dividende distribuite", "Ionescu Ana", persons), "1 000.00");
  await nature("12. Venituri din premii");
  assert.equal(await persons.locator("tbody tr").count(), 0);
  await nature("08. Venituri din dividende");
  await persons.locator("tbody tr", { hasText: "Ionescu Ana" }).waitFor();
  await screen.getByRole("checkbox", { name: "Declarație rectificativă" }).check();
  await screen.getByRole("checkbox", { name: "În rectificativă: Ionescu Ana" }).waitFor();
  await settled();
  const [download] = await Promise.all([page.waitForEvent("download"), click("Generare XML")]);
  assert.match(await readFile(await download.path(), "utf8"), /d_rec="1"/);
  await shot("d205-rectificativa");
  await screen.getByRole("checkbox", { name: "Declarație rectificativă" }).uncheck();
  await settled();
}
