// The editable forms of ANAF: which buttons each declaration has, as the reference program, and what
// "Generare PDF" does. Adobe Reader is not made for Linux, where this runs, so the page believes that
// it is on Windows. ANAF is not asked: the answer of the program is given here.
import assert from "node:assert/strict";

const BUTTONS = {
  "Decont 300": ["Generare PDF"],
  "Decont 301": ["Generare PDF"],
  D394: ["Generare XML", "Generare PDF"],
  D390: ["Generare XML", "Generare PDF"],
};

export default async ({ page }) => {
  const context = await page.context().browser().newContext({ storageState: await page.context().storageState(), locale: "ro-RO" });
  await context.addInitScript(() => Object.defineProperty(navigator, "platform", { get: () => "Win32" }));
  const own = await context.newPage();
  await own.goto(page.url());
  const choose = own.locator("dialog.choose");
  await choose.locator("tbody tr").first().click();
  await choose.getByRole("button", { name: "Accept" }).click();
  await choose.waitFor({ state: "detached" });
  await own.waitForFunction(async () => Boolean((await import("/ui.js")).app.firm));
  const screen = own.locator("#screen");
  const open = async (name, prepare = {}) => {
    await own.evaluate(async ([to, more]) => { const { app, open } = await import("/ui.js"); Object.assign(app, more); await open(to); }, [name, prepare]);
  };
  const made = async () => (await screen.locator("button").allInnerTexts()).map((t) => t.trim()).filter((t) => /^Generare (XML|PDF)/.test(t));

  await open("vat", { declarationMonth: "2026-03" });
  for (const [tab, wanted] of Object.entries(BUTTONS)) {
    await screen.getByRole("button", { name: tab, exact: true }).click();
    await screen.getByRole("button", { name: "Actualizare date" }).waitFor();
    assert.deepEqual(await made(), wanted, tab);
  }
  await open("statements");
  await screen.getByRole("button", { name: "Generare PDF", exact: true }).waitFor();
  assert.deepEqual(await made(), ["Generare PDF"], "the yearly statements");
  assert.equal(await screen.getByText("Arhiva ZIP de atașat").count(), 0, "the form has a button of its own for it");
  await open("declarations", { declarationTab: "d205" });
  await screen.getByRole("button", { name: "Generare PDF", exact: true }).waitFor();
  // There the PDF stands first, as in the reference program.
  assert.deepEqual(await made(), ["Generare PDF", "Generare XML"], "205");
  await open("declarations", { declarationTab: "d710" });
  await screen.getByRole("button", { name: "Generare PDF 710", exact: true }).waitFor();
  assert.deepEqual(await made(), ["Generare PDF 710"], "710");

  // On the computer of the program the form opens after the message, and not before.
  const asked = [];
  const answer = { place: "D300/Martie2026", near: true, open: [], folder: "C:\\LibreConta\\0001\\declaratii\\formulare\\D300\\Martie2026", name: "D300_1_2026_03.zip", zip: null };
  await own.route("**/d300/2026-03/form", (route) => { asked.push("form"); return route.fulfill({ json: answer }); });
  await own.route("**/form-open/**", (route) => { asked.push(new URL(route.request().url()).pathname.split("/form-open/")[1]); return route.fulfill({ json: {} }); });
  const message = own.locator("dialog.official-form");
  await open("vat", { vatTab: "return" });
  await screen.getByRole("button", { name: "Generare PDF", exact: true }).click();
  await message.getByText("Trust this document always").waitFor();
  await message.getByText("Martie2026").waitFor();
  assert.deepEqual(asked, ["form"]);
  await Promise.all([own.waitForResponse("**/form-open/**"), message.getByRole("button", { name: "OK" }).click()]);
  assert.deepEqual(asked, ["form", "D300/Martie2026"]);
  assert.equal(await message.count(), 0);

  // Without Adobe Reader the way to the XML is in the message, where the screen has no button for it.
  await own.route("**/d300/2026-03/xml", (route) => route.fulfill({ json: { name: "D300_1_2026-03.xml", xml: "<d/>" } }));
  await own.route("**/declaration-check", (route) => route.fulfill({ json: { tool: false } }));
  const xmlFrom = async () => {
    const [xml] = await Promise.all([own.waitForEvent("download"), message.getByRole("button", { name: "Generare XML" }).click()]);
    assert.equal(xml.suggestedFilename(), "D300_1_2026-03.xml");
    assert.equal(await message.count(), 0);
  };
  await screen.getByRole("button", { name: "Generare PDF", exact: true }).click();
  await message.getByText("Nu aveți Adobe Reader").waitFor();
  await xmlFrom();
  await own.locator("dialog.offer").getByRole("button", { name: "Nu acum" }).click();
  assert.deepEqual(asked, ["form", "D300/Martie2026", "form"], "the form stays closed");

  // What the official XML would be refused for is said before the form opens.
  assert.equal(await own.getByText("De completat sau de verificat").count(), 0);
  // At another computer both files come as an archive.
  Object.assign(answer, { open: ["Completați banca și contul societății"], near: false, folder: null, zip: Buffer.from("PK-proba").toString("base64") });
  await screen.getByRole("button", { name: "Generare PDF", exact: true }).click();
  await message.getByText("Scoateți-le în același dosar").waitFor();
  await message.locator("li", { hasText: "Completați banca și contul societății" }).waitFor();
  const [file] = await Promise.all([own.waitForEvent("download"), message.getByRole("button", { name: "OK" }).click()]);
  assert.equal(file.suggestedFilename(), "D300_1_2026_03.zip");
  assert.equal(asked.length, 4, "nothing opens there");

  // Where the form cannot be had, the official XML can, also on a screen without its button.
  await own.unroute("**/d300/2026-03/form");
  await own.route("**/d300/2026-03/form", (route) => route.fulfill({ json: { missing: "Formularul nu a putut fi luat de la ANAF" } }));
  await screen.getByRole("button", { name: "Generare PDF", exact: true }).click();
  await message.getByText("Formularul nu a putut fi luat de la ANAF").waitFor();
  await xmlFrom();

  // A refusal is said, and no message about the form comes.
  await own.unroute("**/d300/2026-03/form");
  await own.route("**/d300/2026-03/form", (route) => route.fulfill({ status: 422, json: { error: "Completați datele declarantului în pagina „Alte informații”" } }));
  await screen.getByRole("button", { name: "Generare PDF", exact: true }).click();
  await own.locator("#message", { hasText: "Completați datele declarantului" }).waitFor();
  assert.equal(await message.count(), 0);
  await context.close();
};
