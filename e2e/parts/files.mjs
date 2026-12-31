// The field that chooses a file: its words are those of the program whatever the language of the
// browser, and the field under them works with the keys, a click and a dropped file.
import assert from "node:assert/strict";

export default async ({ page, screen, go, title, click, settled, said, shot, asks, asked }) => {
  const panel = page.locator("dialog.panel").last();
  /** The field with its button and the name beside it. */
  const around = (input) => input.locator("xpath=..");
  const words = async (input) => (await around(input).locator("[aria-hidden]").allTextContents()).join(" | ");
  const chooses = async (work) => {
    const [chooser] = await Promise.all([page.waitForEvent("filechooser", { timeout: 5000 }), work()]);
    return chooser;
  };
  const drop = (input, files) => input.evaluate((node, list) => {
    const data = new DataTransfer();
    for (const { name, type } of list) data.items.add(new File(["x"], name, { type }));
    for (const kind of ["dragover", "drop"]) node.dispatchEvent(new DragEvent(kind, { dataTransfer: data, bubbles: true, cancelable: true }));
  }, files);
  const chosen = (input) => input.evaluate((node) => [...node.files].map((file) => file.name));

  // The browser tells the test about its chooser only once someone listens: listen from the start.
  const heard = () => {};
  page.on("filechooser", heard);

  // --- The balance sheet: one file, inside a label ---
  await go("Situații - Listări", "Bilanț");
  await title("Bilanț");
  const archive = screen.getByLabel("Arhiva ZIP de atașat la PDF");
  assert.equal(await words(archive), "Aleg fișierul… | niciun fișier ales");
  assert.equal(await archive.getAttribute("title"), "", "no tooltip of the browser");
  const [field, button] = [await archive.boundingBox(), await around(archive).locator(".file-button").boundingBox()];
  assert.ok(field.width >= button.width && field.height >= button.height - 1, "the field lies over its button");
  // Tab reaches it, the ring shows on the button, and both keys open the chooser.
  await archive.focus();
  await page.keyboard.press("Shift+Tab");
  await page.keyboard.press("Tab");
  assert.equal(await archive.evaluate((node) => node === document.activeElement), true);
  assert.equal(await around(archive).locator(".file-button").evaluate((node) => getComputedStyle(node).outlineStyle), "solid");
  for (const key of ["Enter", "Space"]) await chooses(() => page.keyboard.press(key));
  await chooses(() => page.mouse.click(button.x + button.width / 2, button.y + button.height / 2));
  await archive.setInputFiles({ name: "acte.zip", mimeType: "application/zip", buffer: Buffer.from("PK") });
  assert.equal(await words(archive), "Aleg fișierul… | acte.zip");
  // What the program empties says so again.
  await archive.evaluate((node) => { node.value = ""; });
  assert.equal(await words(archive), "Aleg fișierul… | niciun fișier ales");
  await drop(archive, [{ name: "poza.png", type: "image/png" }]);
  await said("Fișierul „poza.png” nu se potrivește aici. Alegeți un fișier ZIP");
  assert.deepEqual(await chosen(archive), []);
  await drop(archive, [{ name: "scan.zip", type: "application/zip" }, { name: "alt.zip", type: "application/zip" }]);
  assert.deepEqual(await chosen(archive), ["scan.zip"], "a field for one file takes one");
  assert.equal(await words(archive), "Aleg fișierul… | scan.zip");
  await shot("alegere-fisier");

  // --- The restore page: a field that stands alone in its row keeps its button beside it ---
  await go("Administrare", "Întreținere BD");
  await title("Întreținerea bazei de date");
  await click("Restaurare");
  const old = screen.getByLabel("Arhiva din alt loc");
  assert.equal(await words(old), "Aleg fișierul… | niciun fișier ales");
  const [one, other] = [await around(old).boundingBox(), await screen.getByRole("button", { name: "Restaurează fișierul" }).boundingBox()];
  assert.ok(Math.abs(one.y - other.y) < 10, "the command stays beside its file");
  await click("Salvare / Indexare");

  // --- In a form Enter opens the chooser too, instead of going on to the next field ---
  await go("Administrare", "Preluare stocuri inițiale");
  await title("Preluare stocuri inițiale");
  await click("Preluare din Excel");
  const sheet = screen.getByLabel("Fișierul", { exact: true });
  await sheet.focus();
  await chooses(() => page.keyboard.press("Enter"));
  assert.equal(await sheet.evaluate((node) => node === document.activeElement), true);
  // A narrow cell puts the name under the button, whole.
  assert.equal(await around(sheet).locator(".file-name").evaluate((n) => n.scrollWidth <= n.clientWidth), true, "the name is not cut");
  await click("Renunț");

  // --- Attached files: several at once, dropped on the field, and attached once ---
  await go("Fișiere", "Furnizori");
  await title("Furnizori");
  await screen.locator("tbody tr").first().click();
  await click("Atașamente");
  const several = panel.getByLabel("Fișier de atașat");
  assert.equal(await words(several), "Aleg fișierele… | niciun fișier ales");
  await drop(several, [{ name: "proba-unu.txt", type: "text/plain" }, { name: "proba-doi.txt", type: "text/plain" }]);
  for (const name of ["proba-unu.txt", "proba-doi.txt"]) await panel.getByRole("button", { name, exact: true }).waitFor();
  await settled();
  assert.equal(await words(several), "Aleg fișierele… | 2 fișiere alese");
  for (const name of ["proba-unu.txt", "proba-doi.txt"]) {
    assert.equal(await panel.getByRole("button", { name, exact: true }).count(), 1, `${name} is attached once`);
    await asks(() => panel.getByRole("button", { name: `Elimin ${name}` }).click());
    asked(/Ștergeți fișierul/);
    await panel.getByRole("button", { name, exact: true }).waitFor({ state: "detached" });
  }
  await panel.getByRole("button", { name: "Închid" }).click();

  // --- No field is left with the words of the browser ---
  for (const [menu, item] of [["Administrare", "Cursuri valutare"], ["Administrare", "Setări comerciale"], ["Diverse", "Comenzi"],
    ["Diverse", "Raport fiscal Z"], ["Diverse", "e-Facturi"]]) {
    await go(menu, item);
    await settled();
    const bare = await screen.locator('input[type="file"]').evaluateAll((all) => all.filter((n) => !n.closest(".file-field") && !n.hidden && !n.classList.contains("sr")).length);
    assert.equal(bare, 0, item);
  }
  page.off("filechooser", heard);
};
