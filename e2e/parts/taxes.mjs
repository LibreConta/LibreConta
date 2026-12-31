// The screens of the tax work: VAT journals and returns, statement papers, SAF-T, the
// closing figures and the beneficial owners.
import assert from "node:assert/strict";

export default async function taxes({ page, screen, go, title, click, settled, fill }) {
  await go("Situații", "Jurnale de cumpărări / vânzări");
  await title("Jurnale de cumpărări / vânzări");
  await click("Jurnal de cumpărări");
  await fill({ from: "2026-01-01", to: "2026-03-31" }, screen);
  await screen.locator('[name="to"]').press("Tab");
  await settled();
  await click("TVA deductibilă");
  await screen.locator("th", { hasText: "TVA deductibilă" }).last().waitFor();
  await click("Decont 300");
  await screen.locator('.bar [name="month"]').fill("2026-02");
  await settled();
  await click("Verific conturile de TVA");
  await screen.locator("h2", { hasText: "Rulaje și solduri ale conturilor de TVA" }).waitFor();
  await click("D394");
  await screen.locator('.bar [name="month"]').fill("2026-02");
  await settled();
  await click("Adrese PF fără CNP");
  await screen.locator("p.note", { hasText: "Persoanele fizice fără CNP" }).waitFor();
  await click("Operațiuni");

  await go("Situații", "Declarația 406 \\(SAF-T\\)");
  await title("Declarația 406 (SAF-T)");
  await click("Informații generale");
  await screen.locator('[name="vat_status"]').selectOption("100040");
  await settled();
  await click("Actualizare date");
  await screen.locator("tbody td", { hasText: "Capital subscris" }).first().waitFor();

  await go("Situații", "Bilanț");
  await title("Bilanț");
  await click("Hotărâre AGA");
  await settled();
  const draft = page.locator('textarea[aria-label="Textul documentului"]');
  await page.waitForFunction(() => document.querySelector('textarea[aria-label="Textul documentului"]')?.value.includes("HOTĂRÂREA"));
  assert.match(await draft.inputValue(), /Exemplu SRL/);

  await go("Diverse", "Acționari");
  await title("Acționari / Asociați");
  await click("Beneficiari reali");
  await screen.locator("button", { hasText: "Declarația privind beneficiarii reali" }).waitFor();

  await go("Situații", "Fișe conturi");
  await settled();
  await go("Operații", "Închidere lună");
  await screen.locator("p", { hasText: "Cifra de afaceri pentru plafonul de TVA" }).waitFor();
}
