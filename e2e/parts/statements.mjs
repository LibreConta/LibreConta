// The financial statements: the formula of a row in the syntax of the reference program, its reset, the pages
// of form 30, a broken correlation with both amounts, and the explanatory notes.
import assert from "node:assert/strict";

export default async function statements({ page, screen, go, title, click, said, settled, shot, asks, asked }) {
  await go("Situații", "Bilanț");
  await title("Bilanț");
  await screen.locator('[name="end"]').first().fill("2026-01-31");
  await screen.locator('[name="end"]').first().press("Tab");
  await settled();
  await screen.locator('.bar [name="entity"]').first().selectOption("small");
  await screen.locator("p", { hasText: "Entitate mică:" }).waitFor();

  // Row 8 as the reference program writes it, a wrong account and then a right formula.
  await click("10. Bilanț");
  await screen.locator("tr.heading", { hasText: "A. ACTIVE IMOBILIZATE" }).waitFor();
  const cash = screen.locator('input[data-row="008.1"]');
  const before = await cash.inputValue();
  const opens = async (number) => { await settled(); await screen.getByLabel(`Formula rd. ${number}`, { exact: true }).click(); };
  const dialog = page.locator("dialog.panel");
  const formula = dialog.locator("textarea").first();
  await opens("8");
  assert.equal(await formula.inputValue(), "(5112, d) + (512, d) + (531, d) + (532, d) + (541, d) + (542, d)");
  await formula.fill("(5121, d) + r99");
  await dialog.getByRole("button", { name: "Salvez" }).click();
  await dialog.locator("p.bad", { hasText: "rândul 99 nu există" }).waitFor();
  await formula.fill("(5121, d) + 7");
  await shot("bilant-formula");
  await dialog.getByRole("button", { name: "Salvez" }).click();
  await said("Formula rândului 8 a fost salvată");
  await screen.locator("button.changed").waitFor();
  assert.notEqual(await cash.inputValue(), before);

  // Form 40 has a formula for each column.
  await click("40. Situația activelor imobilizate");
  await opens("10");
  assert.equal(await dialog.locator("textarea").count(), 4);
  await dialog.getByRole("button", { name: "Renunț" }).click();

  // A typed total breaks a correlation, which says both amounts.
  await click("10. Bilanț");
  await screen.locator('input[data-row="049.1"]').fill("999");
  await screen.locator('input[data-row="049.1"]').press("Tab");
  await screen.locator('input.typed[data-row="049.1"]').waitFor();
  await click("Informații generale");
  await screen.locator("tr.bad", { hasText: "F10 rd. 49 = 46 + 47 + 48" }).locator("td", { hasText: /este 999 lei, iar rândurile dau [\d ]+ lei/ }).waitFor();
  await shot("bilant-corelatii");

  // The reset brings back the formulas and drops the typed amount.
  await asks(() => click("Actualizare formule"));
  asked(/Reveniți la formulele standard/);
  await said("Formule refăcute: 1. Sume scrise de mână șterse: 1.");
  await click("10. Bilanț");
  await settled();
  assert.equal(await cash.inputValue(), before);
  assert.equal(await screen.locator("input.typed, button.changed").count(), 0);

  // Form 30 in the five pages of the reference program.
  await click("30. Date informative");
  await screen.locator(".bar.pages button").nth(4).waitFor();
  assert.equal(await screen.locator(".bar.pages button").count(), 5);
  await click("II. Date privind plățile restante");
  await screen.locator("td", { hasText: "contribuția asiguratorie pentru muncă" }).waitFor();
  assert.equal(await screen.locator('button[aria-label^="Formula"]').count(), 0);

  // The notes: a table, a text that stays, and the print of all ten.
  await click("Note explicative");
  await click("5. Situația creanțelor și datoriilor");
  await screen.locator("td", { hasText: "TOTAL CREANȚE" }).waitFor();
  await click("8. Informații privind salariații");
  const text = screen.getByLabel("Textul notei 8");
  await text.fill("Societatea nu are salariați.");
  await text.press("Tab");
  await said("Textul notei 8 a fost salvat");
  await click("9. Indicatori financiari");
  await shot("bilant-nota-9");
  await click("8. Informații privind salariații");
  await settled();
  assert.equal(await text.inputValue(), "Societatea nu are salariați.");
  await page.evaluate(() => { window.printed = window.print; window.print = () => {}; });
  await click("Tipărire note explicative");
  const paper = page.locator("body > .sheet");
  await paper.locator("p", { hasText: "Societatea nu are salariați." }).waitFor({ state: "attached" });
  assert.equal(await paper.locator("section").count(), 10);
  await page.evaluate(() => { dispatchEvent(new Event("afterprint")); window.print = window.printed; });
  await click("Textul standard");
  await page.waitForFunction(() => document.querySelector('textarea[aria-label="Textul notei 8"]')?.value.includes("Numărul mediu de salariați"));

  // What is chosen stands over what is done with it, and "Actualizare date" says what it keeps.
  const [chosen, run] = [await screen.locator(".bar input.date").first().boundingBox(), await screen.getByRole("button", { name: "Actualizare date" }).boundingBox()];
  assert.ok(chosen.y + chosen.height <= run.y + 1, "the buttons stand under the choices");
  assert.match(await screen.getByRole("button", { name: "Actualizare date" }).getAttribute("title"), /Sumele scrise de mână rămân/);
  assert.equal(await screen.getByRole("button", { name: "Tipărire note explicative" }).count(), 1);

  // Micro entities have no notes.
  await screen.locator('.bar [name="entity"]').first().selectOption("micro");
  await screen.locator("p", { hasText: "Microentitate:" }).waitFor();
  assert.equal(await screen.getByRole("button", { name: "Note explicative", exact: true }).isDisabled(), true);
}
