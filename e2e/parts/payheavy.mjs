// Work in hard conditions, the kept timesheet, the register of a day labourer under the
// employees, and the presents of the window of tickets.
import assert from "node:assert/strict";

export default async function payheavy({ page, screen, go, title, row, click, said, cellOf, shot, settled, asks, asked }) {
  const api = (method, path, body) => page.evaluate(async ([m, p, b]) => {
    const { call } = await import("/ui.js");
    return call(m, p, b ?? undefined);
  }, [method, path, body]);
  const firm = await api("POST", "", {
    name: "Proba conditii", tax_code: "98765438", county: "Cluj", city: "Cluj-Napoca", address: "Str. Memorandumului nr. 1", trade_register: "J12/100/2025", caen: "6201",
  });
  const book = (path) => `/${firm.code}${path}`;
  await api("POST", book("/opening/validation"), { month: "2026-01" });
  const person = { hired: "2026-02-01", health_house: "CJ" };
  await api("POST", book("/employees"), { ...person, name: "SUDOR", first_name: "ION", cnp: "2960101410010", salary: "5000.00", contract_number: "1", job: "Sudor" });
  await api("POST", book("/employees"), { ...person, name: "ZILIER", first_name: "DAN", cnp: "1850315120011", salary: "1000.00", contract_number: "2",
    contract: "day_labourer", main_job: false });
  await go("Administrare", "Configurare societăți");
  await title("Configurare societăți");
  await row("Proba conditii").click();
  await click("Lucrez cu societatea selectată");
  await title("Articole contabile");

  // The four values of the reference program, and the lower table of a day labourer: 8 hours at 25 lei.
  await go("Fișiere", "Salariați");
  await title("Salariați");
  await row("SUDOR").click();
  await click("Modific");
  const cas = screen.locator('.form [name="cas"]');
  assert.deepEqual(await cas.locator("option").allTextContents(), ["Normală", "Deosebită", "Specială", "Fără"]);
  await cas.selectOption("hard");
  await click("Salvez");
  await said(/^Salvat: /);
  assert.equal(await cellOf("CAS individuală", "SUDOR"), "Deosebită");
  // The last day of work is typed under the list.
  const lastDay = screen.locator('.under [name="leaves_on"]');
  await lastDay.fill("2026-12-31");
  await lastDay.blur();
  await said(/^Ultima zi de lucru a fost salvată: SUDOR ION, 31\.12\.2026/);
  await settled();
  assert.equal(await lastDay.inputValue(), "2026-12-31");
  await lastDay.fill("");
  await lastDay.blur();
  await said(/nu mai are ultimă zi de lucru/);
  await settled();
  await row("ZILIER").click();
  const register = screen.locator(".family");
  await register.locator("th", { hasText: "Brut/oră" }).waitFor();
  await register.getByRole("button", { name: "Adaug poziție", exact: true }).click();
  await register.locator('[name="hourly"]').fill("25");
  await register.locator('[name="place"]').fill("Apahida");
  assert.equal(await register.locator('[name="gross"]').inputValue(), "200");
  await settled();
  await screen.getByRole("button", { name: "Salvez", exact: true }).first().click();
  await register.locator("td", { hasText: "Apahida" }).waitFor();
  assert.equal(await cellOf("Net", "Apahida", register.locator(".grid")), "135.00");
  await shot("registru-zilier");

  // The employer owes 4%; a present over 300 lei for a holiday is taxed for the rest.
  await go("Operații", "State salarii");
  await title("State salarii");
  await click("Adaug");
  await screen.locator('.form [name="month"]').fill("2026-02");
  await click("Salvez");
  await said(/a fost adăugat/);
  assert.equal(await cellOf("CAS angajator", "Februarie"), "200.00");
  const line = () => screen.locator(".grid").last().locator("tbody tr", { hasText: "SUDOR" });
  await line().click();
  await click("Tichete");
  await click("Adaug tichet");
  const ticket = screen.locator(".ticket").last();
  assert.equal(await ticket.locator('[data-line="occasion"]').isVisible(), false);
  await ticket.locator('[data-line="kind"]').selectOption("present");
  await ticket.locator('[data-line="occasion"]').selectOption("easter");
  await ticket.locator('[data-line="unit"]').fill("500");
  await screen.locator(".form", { has: page.locator(".ticket") }).getByRole("button", { name: "Salvez", exact: true }).click();
  await said("Tichetele au fost salvate");
  await settled();
  assert.equal(await cellOf("Sporuri", "SUDOR", screen.locator(".grid").last()), "200.00");
  await line().click();
  await click("Tichete");
  await screen.getByRole("button", { name: /^Tipărire integrală/ }).click();
  await screen.locator(".printout td", { hasText: "Cadouri, Paște" }).waitFor();
  await click("Înapoi");

  // Unpaid leave is typed in days.
  await title("State salarii");
  await line().click();
  await click("Detalii");
  await screen.locator('.form [name="unpaid_hours"]').fill("2");
  await click("Salvez");
  await said("Linia a fost salvată");
  assert.equal(await cellOf("Timp lucrat", "SUDOR", screen.locator(".grid").last()), "144");
  await line().click();
  await click("Detalii");
  assert.equal(await screen.locator('.form [name="unpaid_hours"]').inputValue(), "2");
  await screen.locator('.form [name="unpaid_hours"]').fill("");
  await click("Salvez");
  await said("Linia a fost salvată");
  await click("Actualizare date");
  await said("Datele au fost actualizate");

  // The timesheet: a typed day changes the totals and stays, until the sheet is made again.
  await title("State salarii");
  await click("Pontaj");
  await title("Foaie colectivă de prezență");
  assert.equal(await cellOf("Lucrat", "SUDOR"), "160");
  await row("SUDOR").click();
  await click("Modific");
  await screen.locator('[data-day="1"]').fill("5n");
  await click("Salvez");
  await said("Linia a fost salvată");
  assert.equal(await cellOf("Lucrat", "SUDOR"), "157");
  assert.equal(await cellOf("N", "SUDOR"), "3");
  await screen.getByRole("button", { name: /^Tipărire(\.\.\.)?$/ }).first().click();
  await screen.locator(".printout p.grand", { hasText: "Total ore lucrate: 157" }).waitFor();
  await shot("pontaj-tiparit");
  await click("Înapoi");
  await title("Foaie colectivă de prezență");
  await click("Înapoi");
  await title("State salarii");

  // `Concedii`: the base of a certificate counts the medical leave before it. As in the reference program, a
  // certificate without its base is asked about.
  await line().click();
  await click("Concedii");
  await title("Concedii");
  await click("Adaug");
  await screen.locator('.form [name="series"]').fill("CC");
  await screen.locator('.form [name="number"]').fill("200");
  await screen.locator('.form [name="diagnosis"]').fill("243");
  await screen.locator('.form [name="code"]').fill("06");
  await screen.locator('.form [name="code"]').blur();
  await screen.locator('.form [name="emergency_code"]').fill("1");
  assert.equal(await screen.locator('.form [name="type"]').inputValue(), "06");
  await screen.locator('.form [name="from"]').fill("2026-02-16");
  await screen.locator('.form [name="to"]').fill("2026-02-20");
  await screen.locator('.form [name="base_days"]').fill("120");
  await screen.locator('.form [name="base_income"]').fill("24300");
  await click("Salvez");
  await said("Salvat");
  assert.equal(await cellOf("Media zilnică (bază calcul)", "243"), "202.50");
  assert.equal(await cellOf("Nr. zile CM", "243"), "5");
  const [february] = await api("GET", book("/payrolls"));
  // The day labourer has income without a sheet of his own.
  await asks(() => api("POST", book(`/payrolls/${february.id}/validation`), {}));
  asked(/venituri de zilieri.*fără borderou/);
  await click("Calcul bază");
  await screen.locator(".printout p", { hasText: "Indemnizația zilnică (bază calcul): 202.5000" }).waitFor();
  await shot("calcul-baza");
  await click("Înapoi");
  await title("Concedii");
  await click("Lista CM");
  await screen.locator(".printout td", { hasText: "CC 200" }).waitFor();
  await click("Înapoi");
  await title("Concedii");
}
