// A list of many hundreds of records: drawn in part, and still whole for the one who works.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

export default async ({ page, screen, go, title, row, click, said, settled }) => {
  const many = 900;
  await page.evaluate(async (many) => {
    const { book } = await import("/ui.js");
    for (let at = 0; at < many; at += 30) {
      await Promise.all(Array.from({ length: Math.min(30, many - at) }, (_, n) => book("POST", "/customers", { name: `Lung ${String(at + n).padStart(4, "0")} SRL`, country: "RO" })));
    }
  }, many);
  await go("Fișiere", "Clienți");
  await title("Clienți");
  const table = screen.locator(".grid").first();
  const drawn = () => table.locator("tbody tr:not(.rest)").count();
  const all = await table.evaluate((node) => node.model.rows().length);
  assert.ok(all >= many, `${all} customers`);
  assert.ok(await drawn() < all / 2, "only a part is drawn");
  assert.match(await table.locator("tbody tr.rest").last().innerText(), /încă \d+ rânduri/);

  // Down the list more of it appears, and the lines stay in their order.
  const before = await drawn();
  await table.evaluate((node) => { node.scrollTop = node.scrollHeight; });
  await page.waitForFunction((n) => document.querySelectorAll("#screen .grid tbody tr:not(.rest)").length > n, before);

  // The last and the first record with the keys, and a far one by its name.
  await table.locator("tbody tr").first().click();
  await table.focus();
  await page.keyboard.press("End");
  const chosen = () => table.evaluate((node) => { const line = node.querySelector('tr[aria-selected="true"]'); const box = line.getBoundingClientRect(); const frame = node.getBoundingClientRect(); return { at: node.model.rows().indexOf(node.model.selected()), seen: box.top >= frame.top - 1 && box.bottom <= frame.bottom + 1, chosen: node.querySelectorAll('tr[aria-selected="true"]').length }; });
  assert.deepEqual(await chosen(), { at: all - 1, seen: true, chosen: 1 });
  await page.keyboard.press("Home");
  assert.deepEqual(await chosen(), { at: 0, seen: true, chosen: 1 });
  await screen.locator('input[type="search"]').fill("Lung 0700");
  await row("Lung 0700 SRL").waitFor();
  assert.equal((await chosen()).seen, true);

  // Its form stands over its own line, and after saving it is still the one that is shown.
  await click("Modific");
  const form = screen.locator(".form.inline");
  await form.waitFor();
  const apart = await page.evaluate(() => { const line = document.querySelector('#screen tr[aria-selected="true"]').getBoundingClientRect(); return Math.abs(document.querySelector("#screen .form.inline").getBoundingClientRect().top - line.top); });
  assert.ok(apart < 4, `the form is ${apart} px away from its line`);
  await form.locator('[name="name"]').fill("Lung 0700 schimbat SRL");
  await click("Salvez");
  await row("Lung 0700 schimbat SRL").waitFor();

  // The file and the paper have every record.
  await click("Export date");
  const [download] = await Promise.all([page.waitForEvent("download"), page.locator("dialog[open]").getByRole("button", { name: "Export", exact: true }).click()]);
  assert.ok((await readFile(await download.path())).length > 20000, "the whole list is in the file");
  await page.locator("dialog[open]").getByRole("button", { name: "Închid" }).click().catch(() => {});
  await page.evaluate(() => dispatchEvent(new Event("beforeprint")));
  assert.equal(await drawn(), all);
  assert.equal(await table.locator("tbody tr.rest").count(), 0);
  await settled();

  await page.evaluate(async () => {
    const { book } = await import("/ui.js");
    const added = (await book("GET", "/customers")).filter((c) => c.name.startsWith("Lung "));
    for (let at = 0; at < added.length; at += 30) await Promise.all(added.slice(at, at + 30).map((c) => book("DELETE", `/customers/${c.id}`)));
  });
};
