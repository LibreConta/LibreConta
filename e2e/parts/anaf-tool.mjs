// DUKIntegrator: the offer to get it, the check that goes on when it is there, and the window that
// opens by itself for a clean declaration. ANAF is not asked: a stand-in answers for the program.
import assert from "node:assert/strict";

const XML = '<declaratie300 xmlns="mfp:anaf:dgti:d300:declaratie:v12" luna="3"/>';
const TOOL = "**/api/maintenance/anaf-tool";

export default async ({ page }) => {
  const own = await page.context().newPage();
  await own.goto(page.url());
  const choose = own.locator("dialog.choose");
  await choose.locator("tbody tr").first().click();
  await choose.getByRole("button", { name: "Accept" }).click();
  await choose.waitFor({ state: "detached" });
  await own.waitForFunction(async () => Boolean((await import("/ui.js")).app.firm));
  await own.evaluate(async (xml) => {
    const { app, open } = await import("/ui.js");
    const { declarationButtons } = await import("/files.js");
    [app.from, app.to] = ["2026-03-01", "2026-03-31"];
    await open("entries");
    document.querySelector("#screen").prepend(...declarationButtons(() => ({ name: "d300-2026-03.xml", xml })));
  }, XML);
  const press = (name) => own.locator("#screen").getByRole("button", { name, exact: true }).first().click();
  const offer = own.locator("dialog.offer");
  const verdict = own.locator("dialog.verdict");

  // The program of the test has no tool: the file is made, and the Admin may get it.
  await Promise.all([own.waitForEvent("download"), press("Generare XML")]);
  await offer.getByText("programul gratuit al ANAF").waitFor();
  await offer.getByRole("button", { name: "Nu acum" }).click();
  await Promise.all([own.waitForEvent("download"), press("Generare XML")]);
  await own.locator("#message", { hasText: "Nu a fost verificat" }).waitFor();
  assert.equal(await offer.count(), 0, "asked once");

  // The PDF needs it, so there it is offered again.
  const bare = { own: false, folder: null, found: [], looked: null, validators: {}, progress: { running: false, what: "", done: 0, whole: 0, error: "", late: [] } };
  const states = [
    { ...bare, progress: { ...bare.progress, running: true, what: "Java, de la Eclipse Temurin", done: 10_000_000, whole: 40_000_000 } },
    { ...bare, progress: { ...bare.progress, error: "Descărcarea de la static.anaf.ro: timp depășit" } },
  ];
  let asked = null;
  await own.route(`${TOOL}/prepare`, (route) => { asked = route.request().postDataJSON(); return route.fulfill({ json: bare }); });
  await own.route(TOOL, (route) => route.fulfill({ json: states.length > 1 ? states.shift() : states[0] }));
  await press("Generare PDF");
  await offer.getByRole("button", { name: "Pregătesc DUKIntegrator" }).click();
  await offer.getByText("Java, de la Eclipse Temurin, 10,0 din 40,0 MB").waitFor();
  await offer.locator(".bad", { hasText: "timp depășit" }).waitFor();
  assert.deepEqual(asked, { kind: "D300" });

  // Ready for this declaration, while others still come: the work that waited goes on.
  states.splice(0, 1, { ...bare, own: true, validators: { D300: "J12.0.1" }, progress: { ...bare.progress, running: true } });
  const checks = [];
  let answer = { tool: true, accepted: true, remarks: "", validator: "J12.0.1", looked: "31.12.2026", window: true, pdf: Buffer.from("%PDF").toString("base64") };
  await own.route("**/declaration-check", (route) => { checks.push(route.request().postDataJSON().pdf); return route.fulfill({ json: answer }); });
  let signed = 0;
  await own.route("**/declaration-sign", (route) => { signed += 1; return route.fulfill({ json: { folder: "x" } }); });
  const [pdf] = await Promise.all([own.waitForEvent("download"), offer.getByRole("button", { name: "Pregătesc DUKIntegrator" }).click()]);
  assert.equal(pdf.suggestedFilename(), "d300-2026-03.pdf");
  await verdict.getByText("Validator ANAF J12.0.1, versiune căutată la ANAF pe 31.12.2026.").waitFor();
  assert.deepEqual([checks, signed], [[true], 0], "a PDF opens no window");
  await verdict.getByRole("button", { name: "Închid" }).click();

  // A clean declaration goes to its signature by itself, one with remarks waits for the user.
  answer = { ...answer, pdf: null };
  await Promise.all([own.waitForResponse("**/declaration-sign"), press("Generare XML")]);
  await verdict.getByText("fără atenționări").waitFor();
  await verdict.getByRole("button", { name: "Închid" }).click();
  for (const [change, button] of [[{ remarks: "A: atenție" }, true], [{ accepted: false, remarks: "E: luna" }, false], [{ window: false }, false]]) {
    answer = { ...answer, accepted: true, remarks: "", window: true, ...change };
    await press("Generare XML");
    await verdict.waitFor();
    assert.equal(await verdict.getByRole("button", { name: "Semnare în DUKIntegrator" }).count() > 0, button, JSON.stringify(change));
    await verdict.getByRole("button", { name: "Închid" }).click();
  }
  answer = { ...answer, window: true, newer: "J13.0.0" };
  await own.evaluate(async () => { const g = await import("/general.js"); g.savePreferences({ ...g.preferences(), sign_after: false }); });
  await press("Generare XML");
  await verdict.getByText("ANAF are un validator mai nou, J13.0.0").waitFor();
  assert.equal(signed, 1, "only once by itself");
  await own.evaluate(async () => { const g = await import("/general.js"); g.savePreferences({ ...g.preferences(), sign_after: true }); });
  await own.close();
};
