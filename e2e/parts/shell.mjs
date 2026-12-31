// What the page and the window of the program say to each other. The window of Windows is not
// here; a stand-in keeps what the page tells it.
import assert from "node:assert/strict";

export default async ({ page }) => {
  const own = await page.context().newPage();
  // Kept outside the page too, which loads itself again after its last word.
  const heard = [];
  await own.exposeFunction("hears", (text) => { heard.push(text); });
  await own.addInitScript(() => { window.told = []; window.ipc = { postMessage: (text) => { window.told.push(text); window.hears(text); } }; });
  await own.goto(page.url());
  await own.waitForFunction(() => window.told.includes("ready"));
  const told = () => own.evaluate(() => window.told.splice(0));
  const says = (name, detail) => own.evaluate(([n, d]) => { dispatchEvent(d === undefined ? new Event(n) : new CustomEvent(n, { detail: d })); }, [name, detail]);
  assert.deepEqual((await told()).filter((text) => text !== "ready"), ["light"], "the frame gets the theme of the page");

  await own.locator("dialog.choose tbody tr").first().click();
  // The company is open when the program asks about the last backup; until then it still takes
  // the messages of before away.
  const open = own.waitForResponse(/\/due\?/);
  await own.locator("dialog.choose").getByRole("button", { name: "Accept" }).click();
  await open;
  await own.locator("dialog.choose").waitFor({ state: "detached" });
  await own.locator("#theme").click();
  await own.locator("#theme").click();
  assert.deepEqual(await told(), ["dark", "light"]);

  // The menu of the browser opens over what is typed, nowhere else.
  const menuOver = (selector) => own.evaluate((s) => document.querySelector(s).dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true })), selector);
  assert.equal(await menuOver("#place"), false);

  // A file goes to the program and is offered by its number; its place on the disk stays there.
  const sent = [];
  let answer = { status: 200, json: { name: "D300 (1).xml", number: 4 } };
  await own.route("**/api/window/file?*", (route) => { sent.push([route.request().url().split("?")[1], route.request().postData()]); return route.fulfill(answer); });
  const save = () => own.evaluate(async () => (await import("/saving.js")).keepFile(new Blob(["<a/>"]), "D300.xml"));
  const offered = own.locator("#message", { hasText: "Salvat în Descărcări: D300 (1).xml" });
  for (const [label, what] of [["Deschide", "open:4"], ["Arată în dosar", "folder:4"]]) {
    await save();
    await offered.getByRole("button", { name: label }).click();
    assert.deepEqual(await told(), [what]);
  }
  assert.deepEqual(sent, [["name=D300.xml", "<a/>"], ["name=D300.xml", "<a/>"]]);
  answer = { status: 422, json: { error: "Discul este plin" } };
  await save();
  await own.locator("#message .error", { hasText: "Discul este plin" }).waitFor();
  // A window that only shows a program started for the browser downloads as a browser does.
  answer = { status: 404, body: "" };
  const [file] = await Promise.all([own.waitForEvent("download"), save()]);
  assert.equal(file.suggestedFilename(), "D300.xml");

  // The cross of the window: what is typed and not saved is asked about first.
  await own.evaluate(async () => (await import("/ui.js")).open("entries"));
  await own.locator("#screen").getByRole("button", { name: "Adaug" }).first().click();
  await own.locator('#screen .form [name="document"]').fill("NESALVAT");
  assert.equal(await menuOver('#screen .form [name="document"]'), true, "paste is there where one types");
  await says("leaving");
  const question = own.locator("dialog.question", { hasText: "nesalvate" });
  await question.waitFor();
  assert.deepEqual(await told(), ["busy"], "the window waits for the answer");
  await question.locator('[data-answer="no"]').click();
  await question.waitFor({ state: "detached" });
  assert.deepEqual(await told(), [], "no means stay");
  assert.equal(await own.locator('#screen .form [name="document"]').inputValue(), "NESALVAT");

  // The program behind the window has ended, or answers with an error: the cross closes the window all the same.
  await own.route("**/api/**", (route) => route.abort());
  await own.evaluate(() => { for (const form of document.querySelectorAll(".form[data-dirty]")) delete form.dataset.dirty; });
  heard.length = 0;
  await says("leaving");
  for (let tries = 0; tries < 300 && !heard.includes("close"); tries += 1) await own.waitForTimeout(100);
  assert.ok(heard.includes("close"), "the window closes");
  await own.close();
};
