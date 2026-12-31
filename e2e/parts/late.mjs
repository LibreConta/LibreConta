// A screen that waits for its data must not draw over the one opened after it.
import assert from "node:assert/strict";

export default async ({ page, screen, go, title, settled }) => {
  let release;
  const held = new Promise((resolve) => { release = resolve; });
  const suppliers = /\/api\/companies\/\d+\/suppliers(\?|$)/;
  await page.route(suppliers, async (route) => { await held; await route.continue(); });
  await go("Fișiere", "Furnizori");
  // `go` would wait for the request that is held here.
  await page.evaluate(() => { import("/ui.js").then((m) => m.open("groups")); });
  await screen.locator("h1", { hasText: "Grupe" }).waitFor();
  release();
  await settled();
  await page.unroute(suppliers);
  assert.equal(await screen.locator("h1").textContent(), "Grupe");
  await go("Fișiere", "Furnizori");
  await title("Furnizori");
};
