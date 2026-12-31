// "Conectare la ANAF": from nothing to a working access, in four steps. ANAF is not asked: the test
// answers for the server and keeps what the screen sent.
import assert from "node:assert/strict";

export default async ({ page, screen, go, title, click, said, settled }) => {
  const state = { enabled: false, connected: false, account: false, has_secret: false, client_id: "", redirect_uri: "", access_expires: 0, refresh_expires: 0, callback: "https://localhost:9002/callback" };
  const sent = [];
  const connect = () => Object.assign(state, { connected: true, access_expires: 1830000000, refresh_expires: 1850000000 });
  const answers = {
    "GET status": () => state,
    "PUT account": () => Object.assign(state, { account: true }),
    "POST check": ({ client_id, client_secret }) => ({ found: client_id === "id-necunoscut" ? "unknown" : client_secret === "secret-gresit" ? "secret" : client_id === "secret-bun" ? "swapped" : "good" }),
    "PUT application": ({ client_id, redirect_uri }) => Object.assign(state, { client_id, redirect_uri, has_secret: true }),
    "PUT switch": ({ on }) => Object.assign(state, { enabled: on }),
    "POST authorization": () => ({ url: `${new URL(page.url()).origin}/anaf/callback?code=cod&state=stare` }),
    "POST code": () => ({ ...connect(), tested: true }),
    "GET companies": () => ["0001"],
  };
  await page.route("**/spv/*", async (route) => {
    const name = `${route.request().method()} ${route.request().url().split("/").pop()}`;
    const body = route.request().postDataJSON?.() ?? null;
    sent.push([name, body]);
    await route.fulfill({ json: answers[name](body ?? {}) });
  });
  const now = screen.locator(".steps .now");
  const step = (name) => now.locator("h3", { hasText: name }).waitFor();
  const named = (name) => now.locator(`[name="${name}"]`);
  const last = (name) => sent.findLast(([n]) => n === name)?.[1];

  await go("Operații", "e-Facturi");
  await title("e-Facturi");
  await click("Configurare");
  await screen.locator("p", { hasText: "Continuați și fără ANAF" }).waitFor();

  // 1. The account: both ways lead straight to the right page of ANAF.
  await step("Cont la ANAF");
  for (const [text, address] of [["Am cont cu utilizator și parolă", /api\/adauga\?/], ["Nu am cont", /inregistrare_v2\/api\?/]]) assert.match(await now.locator("a", { hasText: text }).getAttribute("href"), address);
  assert.equal(await screen.locator(".steps button.step", { hasText: "Certificatul" }).isDisabled(), true, "a later step waits for its turn");
  await now.getByRole("button", { name: "Contul este gata" }).click();

  // 2. The application: every value can be copied.
  await step("Aplicația");
  assert.deepEqual(await now.locator(".copied input").evaluateAll((all) => all.map((i) => i.value)), ["LibreConta", "https://localhost:9002/callback"]);
  await now.locator("p", { hasText: "Servicii › Profil OAuth › Gestionare aplicații › Înregistrare aplicație nouă" }).waitFor();
  await now.getByRole("button", { name: "Aplicația este făcută" }).click();

  // 3. The codes: what is wrong is said beside the field.
  await step("Cele două coduri");
  // Where the user stopped is remembered.
  await go("Operații", "Intrări");
  await title("Intrări");
  await go("Operații", "e-Facturi");
  await title("e-Facturi");
  await settled();
  await step("Cele două coduri");
  const save = () => now.getByRole("button", { name: "Verific și salvez" }).click();
  const fault = (name, text) => now.locator("label", { has: page.locator(`[name="${name}"]`) }).locator(".fault", { hasText: text }).waitFor();
  await save();
  await fault("client_id", "Lipiți codul Client ID");
  await named("client_id").fill("id-necunoscut");
  await save();
  await fault("client_secret", "Lipiți codul Client Secret");
  await named("client_secret").fill("secret-gresit");
  await save();
  await fault("client_id", "ANAF nu cunoaște acest Client ID");
  await named("client_id").fill("id-bun");
  await save();
  await fault("client_secret", "nu este al acestei aplicații");
  assert.equal(last("PUT application"), undefined, "nothing is kept while something is wrong");
  await named("client_id").fill("secret-bun");
  await named("client_secret").fill("id-bun");
  await save();
  await said("Codurile erau inversate");
  assert.deepEqual(last("PUT application"), { client_id: "id-bun", client_secret: "secret-bun", redirect_uri: "https://localhost:9002/callback" });

  // 4. The certificate: ANAF sends the browser back and the assistant takes the answer by itself.
  await step("Certificatul");
  const [tab] = await Promise.all([page.waitForEvent("popup"), now.getByRole("button", { name: "Conectez", exact: true }).click()]);
  await tab.locator("#said", { hasText: "Puteți închide această filă" }).waitFor();
  await said("Conectat la ANAF");
  assert.match(last("POST code").code, /\/anaf\/callback\?code=cod&state=stare$/);
  assert.deepEqual(last("PUT switch"), { on: true }, "the connection is turned on by the same click");
  await screen.locator(".connected", { hasText: "Conectat" }).waitFor();
  // The answer can also be pasted, and is taken as soon as it stands in the field.
  await tab.close();
  await click("Conectez din nou");
  await now.locator("h3", { hasText: "Certificatul" }).waitFor();
  // Without anybody who waits, the page of the answer offers its address.
  const alone = await page.context().newPage();
  await alone.goto(`${new URL(page.url()).origin}/anaf/callback?code=x&state=y`);
  await alone.locator("#address").waitFor({ timeout: 6000 });
  assert.match(await alone.locator("#address").inputValue(), /code=x&state=y/);
  await alone.close();

  await page.unroute("**/spv/*");
  await go("Operații", "Articole contabile");
  await title("Articole contabile");
};
