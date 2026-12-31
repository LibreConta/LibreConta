// The print window of the reference program: a screen and a report stand in it before the printer. The other
// parts print directly, as the harness chooses in the options of the browser.
import assert from "node:assert/strict";

export default async ({ page, go, title }) => {
  const shown = (wanted) => page.evaluate((value) => {
    const kept = JSON.parse(localStorage.getItem("libreconta.general"));
    localStorage.setItem("libreconta.general", JSON.stringify({ ...kept, print_window: value }));
  }, wanted);

  await go("Fișiere", "Plan conturi");
  await title("Plan conturi");
  await shown(true);

  // `print()` of a screen opens the window, where the title and the copies are chosen.
  await page.evaluate(() => print());
  const dialog = page.locator("dialog.preview");
  assert.equal(await dialog.locator('[name="title"]').inputValue(), "Plan conturi");
  await dialog.locator('[name="title"]').fill("Conturile firmei");
  await dialog.locator(".paper h1", { hasText: "Conturile firmei" }).waitFor();
  await dialog.locator('[name="copies"]').fill("2");
  await dialog.getByRole("button", { name: "Tipăresc", exact: true }).click();
  await dialog.waitFor({ state: "detached" });
  assert.equal(await page.locator("body > .sheet > .copy").count(), 2);
  assert.equal(await page.locator("body > .sheet > .copy h1", { hasText: "Conturile firmei" }).count(), 2);
  await page.evaluate(() => {
    dispatchEvent(new Event("afterprint"));
    document.querySelector("body > .sheet").remove();
  });

  // What a report puts on a sheet stands in the same window.
  await page.evaluate(async () => {
    const { printSheet } = await import("/panel.js");
    const { el } = await import("/ui.js");
    printSheet(el("h1", {}, "Situație de probă"));
  });
  for (const name of ["PDF", "Export Excel", "E-mail"]) await dialog.getByRole("button", { name, exact: true }).waitFor();
  assert.equal(await dialog.locator('[name="title"]').inputValue(), "Situație de probă");
  await dialog.getByRole("button", { name: "Închid", exact: true }).click();
  await dialog.waitFor({ state: "detached" });
  assert.equal(await page.locator("body > .sheet").count(), 0, "closing the window prints nothing");
  await shown(false);

  // A chart is saved as a picture, without anything that the policy of the page refuses.
  await go("Operații", "Articole contabile");
  await title("Articole contabile");
  await page.locator("#screen").getByRole("button", { name: "Grafic", exact: true }).first().click();
  const chart = page.locator("dialog.panel");
  await chart.locator('[name="title"]').fill("Grafic de probă");
  const saved = page.waitForEvent("download");
  await chart.getByRole("button", { name: "Salvare", exact: true }).click();
  const { readFile } = await import("node:fs/promises");
  assert.match(await readFile(await (await saved).path(), "utf8"), /Grafic de prob/);
  await chart.getByRole("button", { name: "Închid", exact: true }).click();
  await chart.waitFor({ state: "detached" });
};
