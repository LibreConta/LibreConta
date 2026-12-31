// What a new user meets: the usual places of the buttons, with the lists "Mai multe", and
// reports that start on the month of a new record.
import assert from "node:assert/strict";

export default async ({ page, screen, go, title, settled, shot }) => {
  const kept = await page.evaluate(() => localStorage.getItem("libreconta.general"));
  const prefer = (value) => page.evaluate(async (text) => {
    const { savePreferences, preferences } = await import("/general.js");
    savePreferences({ ...preferences(), ...text });
    (await import("/windows.js")).closeAll();
  }, value);
  await prefer({ buttons: false, interval: false });
  const names = (where) => screen.locator(where).evaluateAll((nodes) => nodes.map((n) => (n.querySelector(".sr") ?? n).textContent.trim()));
  const { from, to } = await page.evaluate(async () => { const { app } = await import("/ui.js"); return { from: app.from, to: app.to }; });
  // The day a new record would get: today, or the end of an interval that is over.
  const today = new Date(`${await page.evaluate(async () => (await import("/ui.js")).newDate())}T12:00`);
  const two = (n) => String(n).padStart(2, "0");
  const month = (date) => `${date.getFullYear()}-${two(date.getMonth() + 1)}`;

  // The documents: the tools in the order of the reference program, the operations at the bottom.
  await go("Operații", "Intrări");
  await title("Intrări");
  assert.deepEqual((await names(".strip .records button")).slice(0, 3), ["Adaug", "Modific", "Șterg"]);
  assert.deepEqual((await names(".strip > .tools > button")).slice(0, 5), ["Căutare", "Export date", "Copiere", "Lipire", "Atașamente"]);
  const foot = await names(".foot .operations > *");
  assert.ok(foot[0].startsWith("Validez") && foot.some((n) => n.startsWith("Tipărire")) && foot.at(-1).startsWith("Devalidez"), foot.join());
  // What the reference program does not have stands in a list, which opens, moves with the arrows and closes.
  const more = screen.locator(".strip button.others");
  await more.click();
  const list = screen.locator(".strip .opens:has(button.others) > .list");
  assert.equal(await list.evaluate((node) => node.matches(":popover-open")), true);
  await page.keyboard.press("ArrowDown");
  assert.equal(await list.evaluate((node) => node.contains(document.activeElement)), true);
  await page.keyboard.press("Escape");
  assert.equal(await list.evaluate((node) => node.matches(":popover-open")), false);
  assert.equal(await page.locator(".window").count(), 1, "Escape closes the list, not the window");
  await shot("asezare-intrari");

  // A report has its own period: the month of a new record, and the arrows go by whole months.
  await go("Situații", "Registru jurnal");
  await title("Registru jurnal");
  const date = (name) => screen.locator(`.when [name="${name}"]`).inputValue();
  assert.equal(await date("from"), `${month(today)}-01`);
  assert.equal(await screen.locator(".when .month").inputValue(), two(today.getMonth() + 1));
  await screen.getByRole("button", { name: "Luna precedentă" }).click();
  await settled();
  const before = new Date(today.getFullYear(), today.getMonth() - 1, 1);
  assert.equal(await date("from"), `${month(before)}-01`);
  await screen.locator(".when .month").selectOption("02");
  await settled();
  await screen.locator(".when .year").selectOption("2026");
  await settled();
  assert.deepEqual([await date("from"), await date("to")], ["2026-02-01", "2026-02-28"]);
  // Two dates that are no whole month leave the name of the month empty.
  await screen.locator('.when [name="to"]').fill("2026-03-15");
  await settled();
  assert.equal(await screen.locator(".when .month").inputValue(), "");
  assert.deepEqual(await page.evaluate(async () => { const { app } = await import("/ui.js"); return [app.from, app.to]; }), [from, to], "the interval of the lists stays");

  // The sheet of an account opens on the period of the report it is asked from.
  await screen.locator(".grid tbody tr").first().click();
  await page.keyboard.press("Control+Home").catch(() => {});
  await screen.getByRole("button", { name: "Fișă debit" }).click();
  await title("Fișe conturi");
  assert.deepEqual([await date("from"), await date("to")], ["2026-02-01", "2026-03-15"]);
  // The arrows go through the accounts and the sheet follows.
  const accounts = screen.locator(".accounts .grid");
  const chosen = await screen.locator('.chosen [name="account"]').inputValue();
  await accounts.focus();
  await page.keyboard.press("ArrowDown");
  await page.waitForFunction((old) => document.querySelector('#screen .chosen [name="account"]').value !== old, chosen);
  await settled();
  assert.equal(await accounts.evaluate((node) => node === document.activeElement), true, "the list keeps the keys");
  await screen.getByRole("button", { name: "În forma T" }).click();
  await settled();
  assert.deepEqual(await screen.locator(".pair h2").allTextContents(), ["Debit", "Credit"]);
  await screen.getByRole("button", { name: "Standard" }).click();
  await settled();
  await shot("asezare-fise-conturi");

  // The balance asks what it shows, proposes the same next time and can be refused.
  await go("Situații", "Balanțe");
  await title("Balanța de verificare");
  await page.evaluate(async () => (await import("/windows.js")).closeAll());
  await page.locator("#menu button", { hasText: /^Balanțe$/ }).evaluate((node) => node.click());
  await page.locator("dialog[open]").getByRole("button", { name: "Renunț" }).click();
  await settled();
  assert.equal(await page.locator(".window").count(), 0, "Renunț shows nothing");

  await page.evaluate((text) => (text === null ? localStorage.removeItem("libreconta.general") : localStorage.setItem("libreconta.general", text)), kept);
  await prefer({});
};
