// TVA I of a company that applies cash VAT: new purchases start with it, and the types that
// never wait for the payment take it away. Leaves the setting and the books as it found them.
import assert from "node:assert/strict";

export default async function fixstock({ page, screen, go, title, fill, click, pick, said, settled }) {
  const tick = screen.locator('.form [name="cash_vat"]');
  const company = screen.getByLabel(/Societatea aplică TVA la încasare/);
  const trade = async (on) => {
    await go("Administrare", "Setări comerciale");
    await title("Setări comerciale");
    await company.setChecked(on);
    await click("Salvez");
    await said("Setările au fost salvate");
  };
  const ticked = async (expected, why) => {
    await settled();
    await page.waitForTimeout(100);
    await settled();
    assert.equal(await tick.isChecked(), expected, why);
  };

  await trade(true);
  await page.keyboard.press("F3");
  await title("Intrări");
  await click("Adaug");
  await fill({ date: "2026-03-20" });
  const supplier = screen.locator('.form [name="partner"] option', { hasText: "Furnizor Test SRL" });
  await supplier.waitFor({ state: "attached" });
  await pick("partner", (await supplier.textContent()).trim());
  await ticked(true, "a purchase of a company with cash VAT starts with TVA I");
  await pick("type", "T - Taxare inversă");
  await ticked(false, "a reverse charge never has TVA I");
  await pick("type", "Factură");
  await ticked(true, "an invoice gets it back");
  await click("Renunț");

  await trade(false);
  await page.keyboard.press("F3");
  await title("Intrări");
  await click("Adaug");
  await ticked(false, "without cash VAT a purchase follows the checked suppliers");
  await click("Renunț");
  await go("Operații", "Articole contabile");
  await title("Articole contabile");
}
