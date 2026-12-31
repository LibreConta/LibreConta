// Fields that act on a key also take what is typed on the keyboard. `fill` does not press
// keys, so the other parts would not see a field that swallows them.
import assert from "node:assert/strict";

export default async ({ page, screen, go, title, click, row }) => {
  const typed = async (field, text) => {
    await field.click();
    await field.fill("");
    await page.keyboard.type(text);
    assert.equal(await field.inputValue(), text);
    await field.fill("");
  };

  await go("Operații", "Producție");
  await title("Producție");
  await click("Adaug");
  await typed(screen.locator('.form [name="price"]').first(), "12.50");
  await click("Renunț");

  await go("Operații", "Ieșiri");
  await title("Ieșiri");
  await click("Adaug");
  await typed(screen.getByLabel("Caută client"), "Client");
  await click("Renunț");

  // As in the reference program: Alt+S deletes while no form is open, and "Ș" is underlined for it.
  await go("Fișiere", "Furnizori");
  await title("Furnizori");
  assert.equal(await screen.getByRole("button", { name: "Șterg", exact: true }).first().getAttribute("data-key"), "s");

  // The box under the table goes by its column, to the value that starts with the text.
  await row("Furnizor Test SRL").click();
  const byName = screen.getByLabel("Caut după Denumire");
  await byName.fill("furn");
  assert.match(await screen.locator('tbody tr[aria-selected="true"]').first().textContent(), /Furnizor/);
  assert.equal(await screen.locator("th", { hasText: "Denumire" }).first().getAttribute("data-sorted"), "up");

  // "Căutare" lists every line that has the text, anywhere in it.
  await click("Căutare");
  const panel = page.locator("dialog.panel");
  await panel.locator('[name="text"]').fill("test");
  await panel.locator(".found tbody tr", { hasText: "Furnizor Test SRL" }).first().waitFor();
  await panel.locator('[name="start"]').check();
  await panel.locator(".found p", { hasText: "Nu s-a găsit nimic" }).waitFor();
  await page.keyboard.press("Escape");
  await panel.waitFor({ state: "detached" });
};
