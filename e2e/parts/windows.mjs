// Work as at a desktop program: the first window with the companies, a purchase typed with the
// keyboard alone, in the row of the table, and several windows at once.
import assert from "node:assert/strict";

export default async ({ page, screen, go, title, row, click, said, settled, range, asks, asked, shot, cellOf }) => {
  const { keyboard } = page;
  const windows = () => page.locator(".window:not([hidden])");
  const focused = () => page.evaluate(() => document.activeElement.name || document.activeElement.dataset.for || document.activeElement.getAttribute("aria-label") || "");
  const type = async (...keys) => {
    for (const key of keys) {
      if (/^(Tab|Enter|Escape|F\d+|Alt\+.|Home|ArrowDown)$/.test(key)) await keyboard.press(key);
      else await keyboard.type(key);
      await page.waitForTimeout(30);
    }
  };

  // The first window: Enter goes on with the company of the last time, to an empty desktop.
  await page.reload();
  const first = page.locator("dialog.choose");
  await first.waitFor();
  await first.locator("tbody tr").first().click();
  await keyboard.press("Enter");
  await first.waitFor({ state: "detached" });
  await page.locator("#firm", { hasText: "Exemplu SRL" }).waitFor();
  await settled();
  assert.equal(await windows().count(), 0, "the desktop is empty");

  // Under the logo stands a line, and another one each time the last window is closed.
  const { sayings, widest } = await page.evaluate(async () => {
    const { SAYINGS } = await import("/sayings.js");
    const node = document.getElementById("saying");
    const shown = node.textContent;
    const widths = SAYINGS.map((text) => { node.textContent = text; return node.getBoundingClientRect().width; });
    node.textContent = shown;
    return { sayings: SAYINGS, widest: Math.max(...widths) };
  });
  assert.ok(widest < 600, `each line fits the smallest window: ${widest}`);
  assert.equal(new Set(sayings).size, sayings.length, "no line stands twice in the list");
  const [emblem, line] = [await page.locator("#emblem").boundingBox(), await page.locator("#saying").boundingBox()];
  assert.ok(line.y >= emblem.y + emblem.height, "the line is under the logo");
  assert.ok(Math.abs(line.x + line.width / 2 - emblem.x - emblem.width / 2) < 1, "and in its middle");
  let last = await page.locator("#saying").textContent();
  for (let turn = 0; turn < 6; turn += 1) {
    await go("Operații", "Articole contabile");
    assert.equal(await page.locator("#saying").textContent(), last, "it stays while a window is open");
    await page.locator(".window.front .control.closes").click();
    await windows().waitFor({ state: "detached" });
    const now = await page.locator("#saying").textContent();
    assert.ok(sayings.includes(now) && now !== last, `another line: ${now}`);
    last = now;
  }
  // The interval stands in the header at once, and can be changed with no window open.
  await page.locator("#interval button").click();
  await page.locator("dialog.panel").getByRole("button", { name: "Aplic" }).click();
  await page.locator("dialog.panel").waitFor({ state: "detached" });
  assert.equal(await page.locator("#message .error").count(), 0);

  // A purchase with the keyboard alone, with the keys that the reference program takes.
  await type("F3");
  await title("Intrări");
  await range("2026-04-01", "2026-04-30");
  await type("Alt+a");
  await screen.locator(".form.inline").waitFor();
  assert.equal(await screen.getByRole("button", { name: "Adaug", exact: true }).isDisabled(), true, "Adaug waits");
  assert.equal(await focused(), "number", "the cursor waits at the number, as in the reference program");
  await type("TAST1", "Tab", "1", "Tab");
  assert.equal(await screen.locator('.form [name="partner"]').evaluate((s) => s.selectedOptions[0].text), "00001 Furnizor Test SRL", "the code brings the supplier");
  await type("Tab", "Tab", "15042026", "Tab");
  assert.equal(await screen.locator('.form [name="date"]').inputValue(), "2026-04-15");
  await shot("tastare-antet");
  await type("Alt+s");
  await said("Documentul TAST1 a fost salvat");
  await settled();
  await type("Alt+l");
  await screen.locator(".form.inline").waitFor();
  assert.equal(await focused(), "item_type");
  await type("Tab", "SERVICIU TASTAT", "Tab", "ORE", "Tab", "Tab", "3", "Tab", "33.3333", "Tab");
  await settled();
  assert.equal(await screen.locator('.form [name="total"]').inputValue(), "121.00", "3 x 33.3333 with 21% VAT");
  await screen.locator('.form [name="account"]').fill("628");
  await shot("tastare-linie");
  await type("Alt+s");
  await said("Linia a fost salvată");
  assert.equal(await cellOf("Total", "TAST1"), "121.00");

  // Up and down go through the documents, and the lines follow.
  await screen.locator(".grid").first().focus();
  await keyboard.press("Home");
  await keyboard.press("End");
  await screen.locator('tr[aria-selected="true"]', { hasText: "TAST1" }).waitFor();

  // Enter goes from cell to cell too, and ends on Salvez.
  await click("Modific");
  await screen.locator('.form [name="number"]').focus();
  // With ">>" open the further columns are cells of the row too, so their number varies.
  const at = () => page.evaluate(() => document.activeElement.textContent.trim());
  let cells = 0;
  while (cells < 20 && (await at()) !== "Salvez") { await keyboard.press("Enter"); cells += 1; }
  assert.equal(await at(), "Salvez");
  assert.ok(cells >= 8, `${cells} cells of the row were passed`);
  await click("Renunț");

  // Several windows at once. What is typed in one of them waits there.
  await click("Modific");
  await screen.locator('.form [name="notes"]').fill("scris pe jumătate");
  await type("F11");
  await title("Furnizori");
  await type("F4");
  await title("Ieșiri");
  assert.equal(await windows().count(), 3);
  await screen.locator("xpath=ancestor::section").getByRole("button", { name: "Minimizare" }).click();
  await title("Furnizori");
  await page.locator("#tray button", { hasText: "Ieșiri" }).click();
  await title("Ieșiri");
  await type("Escape");
  await title("Furnizori");
  const box = await screen.locator("xpath=ancestor::section").boundingBox();
  await page.mouse.move(box.x + 200, box.y + 12);
  await page.mouse.down();
  await page.mouse.move(box.x + 260, box.y + 72, { steps: 4 });
  await page.mouse.up();
  const moved = await screen.locator("xpath=ancestor::section").boundingBox();
  assert.ok(Math.abs(moved.x - box.x - 60) < 3 && Math.abs(moved.y - box.y - 60) < 3, "the title moves the window");
  await page.mouse.dblclick(moved.x + 200, moved.y + 12);
  const whole = await screen.locator("xpath=ancestor::section").boundingBox();
  assert.ok(whole.width >= 1275, "maximized");
  await screen.locator("xpath=ancestor::section").getByRole("button", { name: "Maximizare" }).click();
  await type("Escape");
  await title("Intrări");
  assert.equal(await screen.locator('.form [name="notes"]').inputValue(), "scris pe jumătate");
  await asks(() => keyboard.press("Escape"));
  asked(/păstrarea modificărilor/);
  await page.locator(".window").waitFor({ state: "detached" });

  // The menu with the keyboard, and the document goes away again.
  await type("Alt+o");
  await page.locator("#menu details[open]", { hasText: "Operații" }).waitFor();
  await type("Escape", "F3");
  await title("Intrări");
  await row("TAST1").click();
  await settled();
  assert.equal(await screen.locator('.form').count(), 0);
  await click("Șterg");
  asked(/Ștergeți documentul TAST1/);
  await settled();
  assert.equal(await screen.locator("tbody tr", { hasText: "TAST1" }).count(), 0);
  await go("Operații", "Articole contabile");
};
