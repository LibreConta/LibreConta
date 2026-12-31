// What the usability review asked of single windows, from "Comenzi" to "Declarații". Nothing
// is saved: each record that is started is given up.
import assert from "node:assert/strict";

export default async ({ page, screen, go, title, row, click, fill, settled }) => {
  const open = async (menu, item, heading = item) => {
    await go(menu, item);
    await title(heading);
  };
  const named = (name) => screen.locator(`[name="${name}"]`);
  /** The tooltip of a field, which stands on its label. */
  const hint = (name) => screen.locator("label", { has: page.locator(`[name="${name}"]`) }).getAttribute("title");

  // Orders: the new row says which kind it gets and where that is chosen.
  await open("Diverse", "Comenzi");
  assert.match(await screen.locator("th", { hasText: "Tip comandă" }).getAttribute("title"), /Filtre >>/);
  await click("Adaug");
  await settled();
  assert.equal(await named("kind_shown").inputValue(), "Ieșire");
  assert.equal(await hint("delivery"), "Termenul promis");
  assert.match(await hint("closed"), /goală: comandă activă/);
  await click("Renunț");

  // Contracts: the instalment follows the value, the advance and their number.
  await open("Diverse", "Contracte");
  await click("Adaug");
  await settled();
  assert.equal(await named("currency_shown").inputValue(), "lei");
  await fill({ value: "1200", advance: "200", installments: "12" });
  assert.equal(await named("amount").inputValue(), "83.33");
  assert.match(await hint("amount"), /Nr\. rate/);
  await screen.getByRole("button", { name: "Adaug linie", exact: true }).waitFor();
  await click("Renunț");

  // Deferrals: what the two "rămasă" are is said, and the end of a recorded one follows its months.
  await open("Diverse", "Cheltuieli / venituri în avans");
  await click("Adaug");
  await settled();
  await screen.locator(".form .note", { hasText: "Durata rămasă și Valoarea rămasă" }).waitFor();
  await click("Renunț");
  await row("AS 1").click();
  await click("Modific");
  await settled();
  await fill({ months: "6" });
  assert.equal(await named("stop").inputValue(), "2026-08-01");
  await click("Renunț");

  // Purchases in a currency: the cursor starts in the document number, then the supplier.
  await open("Operații", "Intrări - valută");
  await click("Adaug");
  await settled();
  assert.equal(await page.evaluate(() => document.activeElement.name), "number");
  await page.keyboard.press("Tab");
  assert.equal(await page.evaluate(() => document.activeElement.closest("label")?.querySelector("select")?.name), "partner");
  await click("Renunț");

  // Exchange rates: the button says what it keeps, and a change that is not saved shows.
  await open("Administrare", "Cursuri valutare");
  const keep = screen.getByRole("button", { name: "Salvez sursa și preluarea automată", exact: true });
  const unsaved = screen.getByRole("status").filter({ hasText: "Modificare nesalvată" });
  await keep.waitFor();
  assert.equal(await unsaved.count(), 0);
  await named("automatic").click();
  await unsaved.waitFor();
  assert.match(await keep.getAttribute("class"), /unsaved/);
  await named("automatic").click();
  await unsaved.waitFor({ state: "detached" }).catch(() => unsaved.waitFor({ state: "hidden" }));
  await click("Adaug");
  await settled();
  assert.ok((await page.locator("#rate-currencies option").evaluateAll((all) => all.map((o) => o.value))).includes("USD"));
  await click("Renunț");

  // Point of sale: the client is required, and the button that ends the sale stands apart.
  await open("Diverse", "Operare rapidă \\(POS\\)", "Operare rapidă");
  assert.equal(await named("partner").evaluate((select) => select.required), true);
  const record = screen.getByRole("button", { name: /^Înregistr(are|ez vânzarea)$/ });
  assert.ok(await record.evaluate((button) => parseFloat(getComputedStyle(button).marginLeft) >= 20));
  await screen.locator('[data-by="name"]').check();
  await screen.locator("label", { has: page.locator('[name="search"]'), hasText: "Denumire" }).waitFor();
  await screen.locator('[data-by="barcode"]').check();

  // Z report: the sum of what will be recorded stands under the rows.
  await open("Diverse", "Raport fiscal Z");
  const rows = screen.locator("tbody tr");
  assert.notEqual(await rows.nth(0).locator("select").inputValue(), "", "the first row starts with a client");
  await rows.nth(0).locator('[aria-label="Suma cu TVA"]').fill("1.121,50");
  await screen.getByRole("status").filter({ hasText: "Total raport Z: 1\u00a0121.50 lei" }).waitFor();
  await rows.nth(1).locator('[aria-label="Suma cu TVA"]').fill("10");
  await screen.getByRole("status").filter({ hasText: "fără încasare: 1" }).waitFor();
  await screen.getByText("Rândurile fără sumă sau fără încasare nu se înregistrează.").waitFor();

  // Labels: printing is a command with the printer, apart from the two pages.
  await open("Diverse", "Etichete");
  const print = screen.getByRole("button", { name: "Tipărire" });
  assert.equal(await print.locator(".icon").count(), 1);
  assert.equal(await print.evaluate((button) => getComputedStyle(button).flexGrow), "0");
  await click("Bifez tot");
  await screen.getByRole("checkbox", { name: /^Tipăresc / }).first().waitFor();
  await page.waitForFunction(() => [...document.querySelectorAll('#screen tbody input[type="checkbox"]')].every((box) => box.checked));
  await click("Debifez tot");
  await page.waitForFunction(() => [...document.querySelectorAll('#screen tbody input[type="checkbox"]')].every((box) => !box.checked));

  // Cash register: the operator is asked only for the program that has one, and his password is hidden.
  await open("Administrare", "Setări comerciale");
  const protocol = named("protocol");
  const before = await protocol.inputValue();
  await protocol.selectOption("fiscalnet");
  assert.equal(await named("operator").isDisabled(), true);
  assert.equal(await named("password").isDisabled(), true);
  await protocol.selectOption("succesm7");
  assert.equal(await named("password").isDisabled(), false);
  assert.equal(await named("password").getAttribute("type"), "password");
  await protocol.selectOption(before);
  assert.match(await named("command_folder").getAttribute("placeholder"), /calculatorul cu LibreConta/);

  // e-Invoices: what the tick and the button do together is written, and no empty box stands.
  await open("Operații", "e-Facturi");
  await click("Generare și transmitere");
  await screen.getByText("Bifați la „Preluat” facturile de trimis.").waitFor();
  assert.equal(await screen.locator("div.details").isVisible(), false);

  // Intrastat: the choices stand before the file is made, and the estimate says what it is.
  await open("Diverse", "Declarația Intrastat");
  await click("Declarație de introducere");
  await settled();
  const top = async (node) => (await node.boundingBox()).y;
  const xml = screen.getByRole("button", { name: "Generare XML" });
  for (const name of ["month", "kind", "generation"]) assert.ok(await top(named(name)) < await top(xml), `${name} stands before the file`);
  assert.ok(await screen.getByRole("button", { name: "Șterg datele tastate ale lunii" }).evaluate((button) => parseFloat(getComputedStyle(button).marginLeft) >= 20));
  await screen.locator("p:not(.note)", { hasText: /Introduceri intra-UE \(estimativ, fără TVA\): \d{4}: \d+ lei; \d{4}: \d+ lei\..*pragul/ }).waitFor();

  // Packaging: the units stand in the titles.
  await open("Situații", "Situație ambalaje SGR");
  for (const title of ["Greutate (kg)", "Volum (ml)"]) await screen.locator("th", { hasText: title }).first().waitFor();

  // Day labourers and the rest: the steps and the monthly statements have their names.
  await open("Diverse", "Zilieri, drepturi de autor, arendă", "Zilieri");
  await screen.locator("h2", { hasText: "Borderouri lunare" }).waitFor();
  await screen.locator("p.note", { hasText: "3. „Adaug” sus face borderoul lunii din registru." }).waitFor();

  // Declaration 205: its rules are written, the lower table says whose it is, and only the
  // kinds with two amounts of their own have the two columns.
  await open("Diverse", "Declarația 205, 101, 710", "Declarații anuale și ordine de plată");
  await click("Declarația 205");
  await screen.locator("p.note", { hasText: "se declară în D112, nu aici" }).waitFor();
  const nature = (text) => screen.locator(".natures tbody tr", { hasText: text }).click();
  const titles = async () => (await screen.locator("thead th.by-kind:visible").allTextContents()).map((t) => t.trim());
  await nature("08. Venituri din dividende");
  await screen.locator("h2", { hasText: "Beneficiari: 08. Venituri din dividende" }).waitFor();
  assert.deepEqual(await titles(), ["Dividende distribuite", "Dividende plătite"]);
  await nature("25. Venituri din transferul aurului");
  assert.deepEqual(await titles(), ["Câștig", "Pierdere"]);
  await nature("04. Venituri din activități independente");
  assert.deepEqual(await titles(), []);
  await click("Adaug");
  await settled();
  assert.equal(await named("state").isDisabled(), true);
  assert.equal(await named("foreign_code").isDisabled(), true);
  await named("nonresident").check();
  assert.equal(await named("state").isDisabled(), false);
  await click("Renunț");
  const rectifying = screen.locator("p.note", { hasText: "Cuprinde numai pozițiile corectate" });
  assert.equal(await rectifying.count(), 0);
  await named("d_rec").check();
  await rectifying.waitFor();
  await named("d_rec").uncheck();
  await rectifying.waitFor({ state: "detached" });
};
