// What a name brings with it: a partner that gets another one offers it to its account, and
// the name of an article typed in a free line is that article. All is taken back at the end.
import assert from "node:assert/strict";

export default async ({ page, screen, go, title, row, fill, click, settled, asks, asked, cellOf }) => {
  const code = await page.evaluate(async () => {
    const { book, refresh } = await import("/ui.js");
    const made = await book("POST", "/suppliers", { name: "Nume Vechi SRL", country: "RO" });
    await refresh();
    return made.code;
  });
  const rename = async (from, to) => {
    await go("Fișiere", "Furnizori");
    await title("Furnizori");
    await row(from).click();
    await click("Modific");
    await fill({ name: to });
    await asks(() => page.keyboard.press("Alt+s"));
    asked(/Îi dau denumirea/);
    await row(to).waitFor();
    await settled();
    await go("Fișiere", "Plan conturi");
    await title("Plan conturi");
    assert.equal(await cellOf("Denumire", `401.${code}`), to);
  };
  await rename("Nume Vechi SRL", "Nume Nou SRL");

  // "Carte" is an article with stock; the line starts without a type.
  const sale = await page.evaluate(async () => {
    const { app, book } = await import("/ui.js");
    const [client] = await book("GET", "/customers");
    app.from = "2026-05-01";
    app.to = "2026-05-31";
    return (await book("POST", "/documents", { direction: "out", type: "", number: "8801", partner: client.id, date: "2026-05-06" })).id;
  });
  await go("Operații", "Ieșiri");
  await title("Ieșiri");
  await row("8801").click();
  await settled();
  await click("Adaug linie");
  const line = screen.locator(".form");
  assert.equal(await line.locator('[name="item_type"]').inputValue(), "");
  await line.locator('[name="name"]').fill("carte");
  await line.locator('[name="name"]').press("Tab");
  await settled();
  assert.equal(await line.locator('[name="item_type"]').inputValue(), "01");
  assert.match(await line.locator('[name="item"]').evaluate((s) => s.selectedOptions[0].text), /Carte$/);
  await click("Renunț");

  // Written past the form, such a line is asked about before it is validated.
  await page.evaluate(async (id) => {
    const { book, open } = await import("/ui.js");
    await book("POST", `/documents/${id}/lines`, { name: "Carte", unit: "BUC", rate: "21", quantity: "1", price: "10", account: "707" });
    await open("sales");
  }, sale);
  await row("8801").click();
  await settled();
  await asks(() => click("Validez"));
  asked(/scrisă liber/);
  await settled();

  await page.evaluate(async ([id, partner]) => {
    const { book, refresh } = await import("/ui.js");
    await book("POST", `/documents/${id}/devalidation`, { delete_payments: false });
    await book("DELETE", `/documents/${id}`);
    const found = (await book("GET", "/suppliers")).find((s) => s.code === partner);
    await book("DELETE", `/suppliers/${found.id}`);
    await refresh();
  }, [sale, code]);
};
