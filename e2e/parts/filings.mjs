// "Declarații ANAF": the list, the signature, the sending and the receipts, the menu of a row, the
// messages of SPV and the settings. ANAF is not asked: a stand-in answers for the server and keeps
// what the screen sent.
import assert from "node:assert/strict";
import { unreadable } from "./theme.mjs";

// The year of the books of this test, whatever year it runs in.
const YEAR = 2026;
const PDF = Buffer.from("%PDF-1.4").toString("base64");
const DECLARATIONS = "https://www.anaf.ro/anaf/internet/ANAF/servicii_online/declaratii_electronice";

const declaration = (id, kind, period, state, more = {}) => ({
  id, kind, period, state, rectifying: false, name: `${kind}_1234_${period || "necunoscut"}`, made: `${YEAR}-04-09 09:12:00`, changed: false,
  document: state === "xml" ? "Nesemnat" : "Semnată de Popescu Ana", signer: ["xml", "valid", "errors"].includes(state) ? "" : "Popescu Ana", receipt_id: "", counter_id: "",
  sent: "", sent_by: "", receipt: false, digest: `${kind}-1`, signed: !["xml", "valid", "errors"].includes(state), xml: true, pdf: state !== "xml", ...more,
});
let sendings = 0;
/** Every sending has a time of its own. */
const now = () => { sendings += 1; return { sent: `${YEAR}-04-11 10:00:${String(sendings).padStart(2, "0")}`, sent_by: "ADMIN" }; };
const gone = { sent: `${YEAR}-04-10 09:20:11`, sent_by: "ADMIN" };

export default async ({ page, screen, go, title, click, said, settled, shot }) => {
  const rows = [
    declaration(1, "D300", `${YEAR}-03`, "xml"),
    declaration(2, "D394", `${YEAR}-03`, "signed"),
    declaration(3, "D112", `${YEAR}-02`, "accepted", { ...gone, receipt: true, receipt_id: "1100000005" }),
    declaration(4, "D100", `${YEAR}-02`, "unsure", gone),
    declaration(5, "D390", `${YEAR}-01`, "waiting", { ...gone, receipt_id: "1100000006" }),
    declaration(6, "D205", String(YEAR - 1), "errors", { document: "Are erori: rubrica 12 nu poate fi goală, iar totalul de la rubrica 40 nu corespunde cu suma rândurilor" }),
    declaration(7, "D101", "", "xml"),
    declaration(8, "D406", `${YEAR}-01`, "signed", { ...gone, changed: true }),
    declaration(9, "D710", `${YEAR}-01`, "xml", { conflict: true, document: "În dosar este și un PDF semnat cu alt conținut" }),
  ];
  const other = [declaration(1, "D300", `${YEAR}-03`, "valid", { name: "D300_98765438", rectifying: true })];
  const flags = { folder: "C:\\LibreConta\\0001\\declaratii", extra: "C:\\TEMP", near: true, certificates: true, tool: true, window: true,
    unread: [{ file: "D300_1234_2026_02.pdf", why: "PDF-ul este stricat sau neterminat" }] };
  const sent = [];
  /** The calls of this kind, as `[path, body]`. */
  const calls = (pattern) => sent.filter(([name]) => pattern.test(name));
  const failing = new Set();
  let slow = null;
  let refusing = null;
  let halting = false;
  let answered = null;
  let folder = "C:\\TEMP";
  const certificates = [
    { id: "c1", name: "Popescu Ana (vechi)", issuer: "Exemplu CA", until: `${YEAR - 1}-01-31`, valid: false },
    { id: "c2", name: "Popescu Ana", issuer: "Exemplu CA", until: `${YEAR + 2}-01-31`, valid: true },
  ];
  await page.route(/\/api\/companies\/\d+\/filings(\/.*)?$/, async (route) => {
    const request = route.request();
    const [, code, rest = ""] = /companies\/(\d+)\/filings(\/.*)?$/.exec(request.url());
    const method = request.method();
    const body = request.postDataJSON();
    sent.push([`${method} ${code}${rest}`, body]);
    const list = code === "0001" ? rows : code === "0901" ? other : [];
    if (code === refusing) return route.fulfill({ status: 422, json: { error: "Nu aveți acces" } });
    if (rest === "" || rest === "/scan") return route.fulfill({ json: { rows: list, ...flags } });
    if (rest === "/certificates") return route.fulfill({ json: certificates });
    if (rest === "/messages") return route.fulfill({ json: { messages: [
      { id: "M 1", kind: "RECIPISA", details: "Recipisă pentru D112", created: `${YEAR}04101230` },
      { id: "M2", kind: "NOTIFICARE", details: "Obligații restante", created: `${YEAR}05020800` }], note: "Lista are numai mesajele din SPV ale societății." } });
    if (rest.startsWith("/messages/")) return route.fulfill({ json: { name: "mesaj.pdf", pdf: PDF } });
    const [, id, what = ""] = /^\/(\d+)\/?(.*)$/.exec(rest);
    const row = list.find((r) => r.id === Number(id));
    if (what === "receipt") return route.fulfill({ json: { name: `recipisa-${row.receipt_id}.pdf`, pdf: PDF } });
    if (what === "file/pdf") return route.fulfill({ json: { name: `${row.name}.pdf`, pdf: PDF } });
    if (what === "file/xml") return route.fulfill({ json: { name: `${row.name}.xml`, xml: "<a/>" } });
    if (what === "show") return route.fulfill({ json: {} });
    if (what === "window") return route.fulfill({ json: { folder: "C:\\semnare" } });
    if (slow) await slow;
    if (halting) return route.fulfill({ status: 422, json: { error: "Windows nu poate folosi certificatul", halts: true } });
    if (failing.has(`${row.kind} ${what}`)) return route.fulfill({ status: 422, json: { error: `${row.kind}: rubrica 5 nu este completată` } });
    if (method === "PUT") Object.assign(row, body);
    if (what === "check") Object.assign(row, { state: "valid", document: "Validă", pdf: true });
    if (what === "sign") Object.assign(row, { state: "signed", signed: true, signer: "Popescu Ana", document: "Semnată de Popescu Ana", pdf: true });
    if (what === "check" || what === "sign") return route.fulfill({ json: { ...row, passed: true, remark: "" } });
    if (what === "send" && answered) Object.assign(row, now(), { state: "invalid", changed: false, document: answered });
    else if (what === "send") Object.assign(row, now(), { state: "waiting", changed: false, signer: "Popescu Ana", receipt_id: `11000001${row.id}` });
    if (what === "state" && row.state === "waiting") Object.assign(row, { state: "accepted", receipt: true, document: "Recipisă primită" });
    return route.fulfill({ json: row });
  });
  await page.route("**/api/maintenance/filings-folder", (route) => {
    const body = route.request().postDataJSON();
    sent.push([`${route.request().method()} folder`, body]);
    if (body) folder = body.folder;
    return route.fulfill({ json: { folder } });
  });
  // No address of ANAF is opened: the click on such a link is stopped and its address kept.
  await page.evaluate(() => {
    localStorage.removeItem("libreconta.certificate");
    window.opened = [];
    window.stop = (event) => {
      const link = event.target.closest?.('a[href^="https://"]');
      if (link) { event.preventDefault(); window.opened.push(link.href); }
    };
    document.addEventListener("click", window.stop, true);
  });

  const own = await page.evaluate(async () => (await import("/ui.js")).app.firm.tax_code);
  const lines = screen.locator(".grid tbody tr:not(.rest)");
  const line = (kind) => lines.filter({ has: page.locator(`td:text-matches("^${kind}( rectificativă)?$")`) });
  const column = async (heading) => {
    const titles = await screen.locator(".grid thead th").allTextContents();
    const at = titles.indexOf(heading);
    assert.ok(at >= 0, `${heading} is a column: ${titles}`);
    return lines.evaluateAll((all, n) => all.map((tr) => tr.cells[n].textContent), at);
  };
  const state = (kind, word) => line(kind).locator(".filing-state", { hasText: word }).waitFor();
  const tick = (kind) => line(kind).getByRole("checkbox").check();
  const untick = () => screen.locator('.grid tbody input[type="checkbox"]:checked').evaluateAll((all) => all.forEach((box) => box.click()));
  const filter = async (name, value) => { await screen.locator(`.filters [name="${name}"]`).selectOption(value); };
  const press = (name) => screen.getByRole("button", { name, exact: true }).click();
  const dialog = page.locator("dialog.panel[open]");
  const sending = page.locator("dialog.filing-send");
  const closed = () => page.locator("dialog.panel").waitFor({ state: "detached" });

  /** What stands now is readable in both themes; the theme is left as it was. */
  const readable = async (what) => {
    for (let turn = 0; turn < 2; turn += 1) {
      await page.evaluate(() => { const root = document.documentElement; root.dataset.theme = root.dataset.theme === "dark" ? "light" : "dark"; });
      await settled();
      assert.deepEqual((await page.evaluate(unreadable)).found, [], `${what}, turn ${turn}`);
    }
  };

  // --- Opening and the filters.
  await go("Diverse", "Declarații ANAF");
  await title("Declarații ANAF");
  assert.equal(calls(/^POST 0001\/scan$/).length, 1, "the folders are looked into on opening");
  await screen.getByText("D300_1234_2026_02.pdf: PDF-ul este stricat sau neterminat.").waitFor();
  await readable("a file that cannot be read");
  delete flags.unread;
  assert.deepEqual(await column("Declarația"), ["D300", "D394", "D100", "D112", "D390", "D406", "D710", "D101"], "the newest period first, then by kind");
  assert.deepEqual((await column("Perioada")).slice(0, 2), [`03.${YEAR}`, `03.${YEAR}`]);
  assert.equal(await screen.locator('.filters [name="year"]').inputValue(), String(YEAR));
  // The waiting one has its receipt fetched by itself, and only that one.
  await state("D390", "Depusă, validă");
  assert.deepEqual(await screen.locator(".strip .opens .list button").allTextContents(), ["Validez fără semnătură", "Semnare în fereastra DUKIntegrator",
    "Scriu ID-ul recipisei", "Pagina ANAF a recipisei", "Deschid fișierul", "Deschid dosarul"], "what stands under „Mai multe”");
  assert.deepEqual(calls(/\/state$/).map(([name]) => name), ["POST 0001/5/state"]);
  await state("D300", "XML, neverificat");
  await state("D394", "Semnată, de depus");
  await state("D100", "Depunere nesigură");
  await line("D406").locator("td", { hasText: "Fișier schimbat după depunere" }).waitFor();
  await filter("year", String(YEAR - 1));
  assert.deepEqual(await column("Declarația"), ["D205", "D101"], "what has no period is there in every year");
  await state("D205", "Are erori");
  await screen.locator(".filing-detail", { hasText: "nu corespunde cu suma rândurilor" }).waitFor();
  await filter("month", "year");
  assert.deepEqual(await column("Declarația"), ["D205"]);
  await filter("month", "");
  await filter("year", String(YEAR));
  await filter("month", "2");
  assert.deepEqual(await column("Declarația"), ["D100", "D112"]);
  await filter("month", "");
  await filter("kind", "D394");
  assert.deepEqual(await column("Declarația"), ["D394"]);
  await filter("kind", "");
  for (const [group, kinds] of [["due", ["D300", "D394", "D406", "D710", "D101"]], ["sent", ["D112", "D390"]], ["problems", ["D100"]]]) {
    await filter("group", group);
    assert.deepEqual(await column("Declarația"), kinds, group);
  }
  await filter("group", "");
  // The tick of the head ticks what is shown; a filter takes the ticks of what it hides.
  const head = screen.getByRole("checkbox", { name: "Bifez tot ce se vede" });
  await head.check();
  assert.equal(await screen.locator(".grid tbody input:checked").count(), 8);
  assert.equal(await screen.locator(".grid.numbered").count(), 0, "the tick in the corner does not number the lines");
  await filter("kind", "D394");
  await filter("kind", "");
  assert.equal(await screen.locator(".grid tbody input:checked").count(), 1);
  assert.equal(await head.evaluate((box) => box.indeterminate), true);
  await untick();
  await shot("declaratii-lista");

  // --- One declaration from XML to accepted. The certificate is asked first, the dialog next.
  await line("D300").locator("td").nth(2).click();
  await press("Depun la ANAF");
  await dialog.getByText("LibreConta nu îl vede").waitFor();
  assert.equal(await dialog.getByRole("radio").first().isDisabled(), true, "an expired certificate cannot be chosen");
  await dialog.getByText("nu mai este valabil").waitFor();
  assert.equal(await dialog.getByRole("radio").nth(1).isChecked(), true);
  await dialog.getByRole("button", { name: "Aleg", exact: true }).click();
  await sending.getByText(`D300 · 03.${YEAR} · Exemplu SRL · CUI ${own} · va fi semnată acum`).waitFor();
  await sending.getByText("Depunerea este un act oficial și nu se poate lua înapoi din program.").waitFor();
  assert.equal(await page.evaluate(() => document.activeElement.textContent), "Renunț", "Enter alone sends nothing");
  await shot("declaratii-depunere");
  await readable("the dialog of sending");
  await sending.getByRole("button", { name: "Renunț" }).click();
  await closed();
  await settled();
  assert.deepEqual(calls(/\/send$/), [], "Renunț sends nothing");
  await screen.locator(".filing-certificate", { hasText: "Popescu Ana" }).waitFor();
  await press("Depun la ANAF");
  await sending.getByRole("button", { name: "Depun o declarație" }).click();
  await said(`D300 03.${YEAR} a fost depusă.`);
  await state("D300", "Depusă, așteaptă starea");
  assert.deepEqual(calls(/\/send$/), [["POST 0001/1/send", { certificate: "c2", agreed: true, again: false, seen: { digest: "D300-1", signed: false, signer: "", sent: "" } }]]);
  // Three seconds later the receipt is asked for, once.
  await state("D300", "Depusă, validă");
  assert.equal(calls(/^POST 0001\/1\/state$/).length, 1);

  // --- Two are ticked and one fails: the other goes on, and the reason stays in the row.
  failing.add("D394 sign");
  await tick("D394");
  await tick("D101");
  await press("Validez și semnez");
  await said("Semnate: 1 din 2. Celelalte au motivul în coloana „Stare document”.");
  await line("D394").locator(".filing-text.bad", { hasText: "D394: rubrica 5" }).waitFor();
  await state("D101", "Semnată, de depus");
  assert.equal(await line("D394").getByRole("checkbox").isChecked(), true, "what failed stays ticked");
  assert.equal(await line("D101").getByRole("checkbox").isChecked(), false);
  failing.clear();
  failing.add("D394 send");
  await tick("D101");
  await press("Depun la ANAF");
  await sending.getByText("semnată de Popescu Ana").first().waitFor();
  await sending.getByRole("button", { name: "Depun 2 declarații" }).click();
  await said("Depuse: 1 din 2.");
  await line("D394").locator(".filing-text.bad", { hasText: "D394: rubrica 5" }).waitFor();
  await state("D101", "Depusă");
  failing.clear();
  await untick();

  // --- "Opresc după aceasta" leaves the rest alone.
  rows.find((r) => r.id === 2).state = "signed";
  Object.assign(rows.find((r) => r.id === 7), { state: "xml", sent: "" });
  await press("Actualizare");
  await settled();
  let free;
  slow = new Promise((resolve) => { free = resolve; });
  await tick("D394");
  await tick("D101");
  const before = calls(/\/sign$/).length;
  await press("Validez și semnez");
  await screen.locator(".filing-progress", { hasText: "1 din 2: D394" }).waitFor();
  await press("Depun la ANAF");
  await said("Așteptați să se termine lucrul în curs");
  await press("Opresc după aceasta");
  slow = null;
  free();
  await said("Am oprit: o declarație nu a fost începută.");
  assert.equal(calls(/\/sign$/).length, before + 1);
  await untick();

  // --- Without signature.
  await line("D101").locator("td").nth(2).click();
  await press("Validez fără semnătură");
  await state("D101", "Validă, nesemnată");
  assert.deepEqual(calls(/\/check$/), [["POST 0001/7/check", {}]]);
  // A sent one among the ticked is not validated, and its row says why.
  await tick("D101");
  await tick("D112");
  await press("Validez fără semnătură");
  await said("Validate: 1 din 2.");
  await line("D112").locator(".filing-text.bad", { hasText: "Nevalidată: este deja depusă" }).waitFor();
  assert.equal(calls(/^POST 0001\/3\/check$/).length, 0);
  await untick();

  // --- What stops every declaration stops the work: the token is not asked again and again.
  halting = true;
  const checks = calls(/\/check$/).length;
  await tick("D101");
  await tick("D710");
  await press("Validez fără semnătură");
  await said("Am oprit (Windows nu poate folosi certificatul)");
  assert.equal(calls(/\/check$/).length, checks + 1);
  halting = false;
  await untick();

  // --- One that ANAF refuses is not filed, says why, and can go again as it is.
  Object.assign(rows.find((r) => r.id === 2), { state: "signed", sent: "", receipt_id: "", signer: "Popescu Ana" });
  await press("Actualizare");
  await settled();
  await tick("D394");
  answered = "Certificatul nu are drept de depunere pentru acest CUI";
  await press("Depun la ANAF");
  await sending.getByRole("button", { name: "Depun o declarație" }).click();
  await said(`D394 03.${YEAR}: Respinsă de ANAF: ${answered}`);
  await state("D394", "Respinsă");
  assert.equal(await line("D394").getByRole("checkbox").isChecked(), true, "it is still to be filed");
  answered = null;
  await press("Depun la ANAF");
  await sending.getByText("respinsă de ANAF la 11.04.").waitFor();
  await sending.getByRole("button", { name: "Depun o declarație" }).click();
  await said(`D394 03.${YEAR} a fost depusă.`);
  await state("D394", "Depusă, validă");
  assert.deepEqual(calls(/^POST 0001\/2\/send$/).slice(-2).map(([, body]) => [body.again, body.seen.sent !== ""]), [[false, false], [false, true]]);
  Object.assign(rows.find((r) => r.id === 2), { state: "signed", sent: "", receipt_id: "", receipt: false });
  await press("Actualizare");
  await settled();

  // --- With errors at ANAF: it goes again only when it is chosen alone.
  Object.assign(rows.find((r) => r.id === 2), gone, { state: "faulty", document: "Documentul are erori de validare", receipt_id: "1100000099" });
  await press("Actualizare");
  await settled();
  await tick("D394");
  await tick("D101");
  await press("Depun la ANAF");
  await sending.getByText("nu este în listă").waitFor();
  assert.equal(await sending.locator("li").count(), 1);
  await sending.getByRole("button", { name: "Renunț" }).click();
  await closed();
  await untick();
  await line("D394").locator("td").nth(2).click();
  await press("Depun la ANAF");
  await sending.getByText("depusă cu erori la 10.04.").waitFor();
  await sending.getByRole("button", { name: "Renunț" }).click();
  await closed();
  Object.assign(rows.find((r) => r.id === 2), { state: "signed", sent: "", receipt_id: "", document: "Semnată de Popescu Ana" });
  await press("Actualizare");
  await settled();

  // --- Beside another one of the same period it goes only with its tick, as `again`.
  rows.find((r) => r.id === 2).twin = "D394_1234_alta";
  await press("Actualizare");
  await settled();
  await line("D394").locator("td").nth(2).click();
  await press("Depun la ANAF");
  await sending.getByText(`în listă mai este D394_1234_alta, pentru aceeași perioadă`).waitFor();
  await readable("the dialog with a second declaration of the period");
  const unticked = calls(/\/send$/).length;
  await sending.getByRole("button", { name: "Depun o declarație" }).click();
  await sending.locator(".fault", { hasText: "Bifați după ce ați verificat în listă" }).waitFor();
  assert.equal(calls(/\/send$/).length, unticked, "nothing goes without the tick");
  await sending.getByRole("checkbox", { name: /Am verificat care este declarația bună/ }).check();
  await sending.getByRole("button", { name: "Depun o declarație" }).click();
  await said(`D394 03.${YEAR} a fost depusă.`);
  assert.equal(calls(/\/send$/).at(-1)[1].again, true);
  await state("D394", "Depusă, validă");
  Object.assign(rows.find((r) => r.id === 2), { twin: "", state: "signed", sent: "", receipt_id: "", receipt: false, document: "Semnată de Popescu Ana" });
  await press("Actualizare");
  await settled();

  // --- Two variants in the folder: a person chooses first.
  await line("D710").locator("td").nth(2).click();
  await line("D710").locator("td", { hasText: "PDF semnat cu alt conținut" }).waitFor();
  const quiet = calls(/\/send$/).length;
  await press("Depun la ANAF");
  await said("are două variante în dosar");
  assert.equal(calls(/\/send$/).length, quiet);

  // --- An unsure sending needs its tick; a changed file goes again; the sent one stays out.
  await tick("D100");
  await tick("D406");
  await tick("D112");
  await press("Depun la ANAF");
  await sending.getByText(`înlocuiește depunerea din 10.04.${YEAR}`).waitFor();
  await sending.getByText("O declarație depusă deja, cu erori sau cu două variante nu este în listă.").waitFor();
  const count = calls(/\/send$/).length;
  await sending.getByRole("button", { name: "Depun 2 declarații" }).click();
  await sending.locator(".fault", { hasText: "Bifați după ce ați verificat în SPV" }).waitFor();
  assert.equal(calls(/\/send$/).length, count, "nothing goes without the tick");
  await sending.getByRole("checkbox", { name: /Verificați întâi în SPV/ }).check();
  await sending.getByRole("button", { name: "Depun 2 declarații" }).click();
  await said("Depuse: 2 din 2.");
  assert.deepEqual(calls(/\/send$/).slice(count).map(([name, body]) => [name, body.again, body.seen.sent]), [["POST 0001/4/send", true, gone.sent], ["POST 0001/8/send", true, gone.sent]]);
  await untick();
  await line("D112").locator("td").nth(2).click();
  await press("Depun la ANAF");
  await said("este deja depusă și fișierul nu s-a schimbat");

  // --- The menu of a row, with the mouse and with the keys.
  const menu = page.getByRole("menu");
  const items = () => menu.getByRole("menuitem").allTextContents();
  const five = ["Actualizez starea", "Deschid fișierul", "Deschid dosarul", "Recipisa", "Pagina ANAF a recipisei"];
  await line("D112").locator("td").nth(3).click({ button: "right" });
  assert.deepEqual(await items(), five, "what is sent has no „Depun la ANAF”");
  await page.locator(".window.front .titlebar .title").click();
  await menu.waitFor({ state: "detached" });
  await line("D394").locator("td").nth(3).click({ button: "right" });
  assert.deepEqual(await items(), [...five, "Depun la ANAF"]);
  assert.equal(await line("D394").getAttribute("aria-selected"), "true");
  const focused = () => page.evaluate(() => document.activeElement.textContent);
  assert.equal(await focused(), "Actualizez starea");
  await page.keyboard.press("ArrowDown");
  assert.equal(await focused(), "Deschid fișierul");
  await page.keyboard.press("ArrowUp");
  await page.keyboard.press("ArrowUp");
  assert.equal(await focused(), "Depun la ANAF", "the arrows go round");
  await page.keyboard.press("Escape");
  await menu.waitFor({ state: "detached" });
  await title("Declarații ANAF");
  for (const key of ["Shift+F10", "ContextMenu"]) {
    await page.keyboard.press(key);
    assert.deepEqual(await items(), [...five, "Depun la ANAF"], key);
    assert.equal(await menu.count(), 1);
    await page.keyboard.press("Escape");
    await menu.waitFor({ state: "detached" });
  }
  await page.keyboard.press("Shift+F10");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await menu.waitFor({ state: "detached" });
  await settled();
  assert.equal(calls(/^POST 0001\/2\/show$/).length, 1);

  // --- Files, the receipt and the page of ANAF.
  const saved = async (work) => (await Promise.all([page.waitForEvent("download"), work()]))[0].suggestedFilename();
  await line("D112").locator("td").nth(2).click();
  assert.equal(await saved(() => press("Recipisa")), "recipisa-1100000005.pdf");
  await said("Recipisa este în Descărcări. O deschideți și o tipăriți din programul de PDF.");
  assert.equal(await saved(() => press("Deschid fișierul")), `D112_1234_${YEAR}-02.pdf`);
  await press("Pagina ANAF a recipisei");
  await said(`ID-ul recipisei a fost copiat; lipiți-l în pagina ANAF, cu codul fiscal ${own}.`);
  assert.deepEqual(await page.evaluate(() => window.opened), ["https://stare.anaf.ro/StareD112/"]);
  await line("D394").locator("td").nth(2).click();
  await press("Recipisa");
  await said("nu este depusă, deci nu are recipisă");
  await press("Semnare în fereastra DUKIntegrator");
  await said("PDF-ul semnat apare în C:\\semnare");

  // --- The numbers typed by hand.
  await press("Scriu ID-ul recipisei");
  await dialog.locator('[name="receipt_id"]').fill("12a34");
  assert.equal(await dialog.locator('[name="receipt_id"]').inputValue(), "1234", "digits only");
  await dialog.locator('[name="counter_id"]').fill("REG-7");
  await dialog.locator('[name="counter_id"]').press("Enter");
  await closed();
  await said("Salvat");
  assert.deepEqual(calls(/^PUT 0001\/2$/), [["PUT 0001/2", { receipt_id: "1234", counter_id: "REG-7" }]]);
  assert.ok((await column("ID recipisă")).includes("1234"));

  // --- Settings, as an Admin; the column "ID ghișeu".
  assert.equal(await screen.locator(".grid thead th", { hasText: "ID ghișeu" }).count(), 0);
  await press("Setări");
  assert.equal(await dialog.locator('[name="folder"]').inputValue(), flags.folder);
  assert.equal(await dialog.locator('[name="folder"]').getAttribute("readonly"), "");
  assert.equal(await dialog.locator('[name="extra"]').inputValue(), "C:\\TEMP");
  await dialog.getByRole("button", { name: "Deschid dosarul" }).click();
  await settled();
  assert.equal(calls(/\/show$/).length, 2);
  await dialog.getByRole("checkbox", { name: "Arăt coloana ID ghișeu" }).check();
  assert.ok((await column("ID ghișeu")).includes("REG-7"));
  assert.equal(await dialog.getByRole("checkbox", { name: "Descarc singur recipisele în așteptare" }).isChecked(), true);
  await dialog.getByRole("checkbox", { name: "Descarc singur recipisele în așteptare" }).uncheck();
  await dialog.locator('[name="extra"]').fill("");
  await dialog.getByRole("button", { name: "Salvez dosarul" }).click();
  await closed();
  await said("Nu se mai urmărește alt dosar");
  assert.deepEqual(calls(/^PUT folder$/), [["PUT folder", { folder: "" }]]);
  // Not fetched by itself any more.
  rows.find((r) => r.id === 5).state = "waiting";
  // Those that were just sent still ask for their receipts; row 5 is not one of them.
  const asked = calls(/^POST 0001\/5\/state$/).length;
  await press("Actualizare");
  await state("D390", "Depusă, așteaptă starea");
  await settled();
  assert.equal(calls(/^POST 0001\/5\/state$/).length, asked);
  // The general preferences keep those of this screen.
  await press("Setări");
  await dialog.getByRole("button", { name: "DUKIntegrator…" }).click();
  await title("Întreținerea bazei de date");
  await screen.getByRole("button", { name: "Salvez preferințele" }).click();
  await said("Preferințele au fost salvate");
  const kept = await page.evaluate(() => JSON.parse(localStorage.getItem("libreconta.general")));
  assert.deepEqual([kept.filing_counter, kept.filing_receipts], [true, false]);
  await page.locator(".window.front .control.closes").click();
  await title("Declarații ANAF");

  await readable("the list");

  // --- Without DUKIntegrator it is offered; without certificates the way by hand is told.
  flags.tool = false;
  await press("Actualizare");
  await settled();
  await line("D101").locator("td").nth(2).click();
  await press("Validez și semnez");
  await page.waitForFunction(() => document.querySelector("dialog.offer"));
  await page.locator("#screen .grid").click();
  await page.locator("dialog.offer").waitFor({ state: "detached" });
  Object.assign(flags, { tool: true, certificates: false, near: false });
  await press("Actualizare");
  await settled();
  const signs = calls(/\/(sign|send)$/).length;
  await line("D101").locator("td").nth(2).click();
  for (const name of ["Validez și semnez", "Depun la ANAF", "Alege certificatul"]) {
    await press(name);
    assert.equal(await dialog.locator("ol.filing-steps > li").count(), 3, name);
    await dialog.getByRole("button", { name: "Închid" }).click();
    await closed();
  }
  await press("Depun la ANAF");
  const link = dialog.getByRole("link", { name: "Depunere declarații la ANAF" });
  assert.equal(await link.getAttribute("href"), DECLARATIONS);
  for (const name of ["Validez fără semnătură", "Semnare în fereastra DUKIntegrator", "Deschid fișierul", "Scriu ID-ul recipisei"]) await dialog.getByRole("button", { name }).waitFor();
  await dialog.getByRole("button", { name: "Scriu ID-ul recipisei" }).click();
  await dialog.locator('[name="receipt_id"]').waitFor();
  await dialog.getByRole("button", { name: "Renunț" }).click();
  await closed();
  assert.equal(calls(/\/(sign|send)$/).length, signs);
  await press("Deschid dosarul");
  await said("Dosarul se deschide numai pe calculatorul programului");
  Object.assign(flags, { certificates: true, near: true });
  await press("Actualizare");
  await settled();

  // --- A scan that is refused says so and does not call the folder empty.
  refusing = "0001";
  await press("Actualizare");
  await screen.locator('[role="alert"]', { hasText: "Nu aveți acces" }).waitFor();
  assert.ok((await lines.count()) > 0, "what was read before stays");
  refusing = null;
  await press("Actualizare");
  await screen.locator('[role="alert"]').waitFor({ state: "detached" });
  await settled();

  // --- SPV: nothing is asked by itself.
  await screen.getByRole("button", { name: "SPV", exact: true }).click();
  await screen.locator(".grid p.empty", { hasText: "Apăsați „Actualizez mesajele”" }).waitFor();
  await settled();
  assert.deepEqual(calls(/messages/), []);
  assert.equal(await screen.getByRole("button", { name: /Mai multe/ }).count(), 0, "no empty list on this page");
  assert.equal(await screen.locator('.filters [name="days"]').inputValue(), "60");
  await press("Actualizez mesajele");
  await lines.first().waitFor();
  assert.deepEqual(calls(/^POST 0001\/messages$/), [["POST 0001/messages", { certificate: "c2", days: 60 }]]);
  assert.deepEqual(await column("Data"), [`02.05.${YEAR} 08:00`, `10.04.${YEAR} 12:30`]);
  await screen.locator(".filing-said", { hasText: "numai mesajele din SPV" }).waitFor();
  await readable("the messages");
  await screen.locator('input[name="search"]').fill("restante");
  assert.deepEqual(await column("Tip"), ["NOTIFICARE"]);
  await screen.locator('input[name="search"]').fill("");
  assert.equal(await saved(() => screen.getByRole("button", { name: /^Deschid RECIPISA/ }).click()), "mesaj.pdf");
  assert.equal(await saved(() => screen.getByRole("button", { name: /^Deschid NOTIFICARE/ }).click()), "mesaj.pdf");
  assert.deepEqual(calls(/messages\//).map(([name]) => name), ["POST 0001/messages/M%201", "POST 0001/messages/M2"]);
  await screen.getByRole("button", { name: "Declarații", exact: true }).click();
  await line("D101").waitFor();
  assert.ok(calls(/^GET 0001$/).length >= 1, "back on the list, without looking in the folders again");

  // --- All companies: a column more, a company that refuses is left out, the action goes to its own.
  const companies = (url) => url.pathname === "/api/companies";
  await page.route(companies, async (route) => {
    const list = await (await route.fetch()).json();
    const own = list.find((c) => c.code === "0001");
    return route.fulfill({ json: [own, { ...own, code: "0901", name: "Partener Nou SRL", tax_code: "98765438" },
      { ...own, code: "0902", name: "Refuz SRL" }, { ...own, code: "0903", name: "Închis SRL", blocked: true }] });
  });
  refusing = "0902";
  await filter("society", "all");
  await screen.locator(".grid thead th", { hasText: "Societatea" }).waitFor();
  await settled();
  assert.equal(calls(/^POST 0901\/scan$/).length, 1);
  assert.equal(calls(/0903/).length, 0, "a blocked one is not asked");
  assert.ok((await column("Societatea")).includes("Partener Nou SRL"));
  const foreign = lines.filter({ hasText: "Partener Nou SRL" });
  await foreign.locator("td").nth(2).click();
  await press("Depun la ANAF");
  await sending.getByText(`D300 rectificativă · 03.${YEAR} · Partener Nou SRL · CUI 98765438 · va fi semnată acum`).waitFor();
  await sending.getByRole("button", { name: "Depun o declarație" }).click();
  await said("a fost depusă");
  assert.equal(calls(/^POST 0901\/1\/send$/).length, 1);
  // Its receipt is asked for three seconds later; the stand-in stays until then.
  await foreign.locator(".filing-state", { hasText: "Depusă, validă" }).waitFor();
  await filter("society", "");
  await settled();
  refusing = null;
  await page.unroute(companies);

  // --- A clean declaration leads here; an empty folder says what to do.
  await page.locator(".window.front .control.closes").click();
  const kept_ = rows.splice(0);
  await page.route("**/declaration-check", (route) => route.fulfill({ json: { tool: true, accepted: true, remarks: "", validator: "J1", looked: "", window: false, pdf: null } }));
  await page.evaluate(async () => {
    const { open } = await import("/ui.js");
    const { declarationButtons } = await import("/files.js");
    await open("entries");
    document.querySelector("#screen").prepend(...declarationButtons(() => ({ name: "d300.xml", xml: '<a xmlns="mfp:anaf:dgti:d300:declaratie:v12"/>' }), { label: "Declar" }));
  });
  await saved(() => screen.getByRole("button", { name: "Declar", exact: true }).click());
  await page.locator("dialog.verdict").getByRole("button", { name: "Declarații ANAF" }).click();
  await title("Declarații ANAF");
  await screen.locator(".grid p.empty", { hasText: "Apăsați „Generare XML” în ecranul declarației și reveniți aici." }).waitFor();
  await press("Depun la ANAF");
  await said("Nu este nicio declarație în listă.");
  rows.push(...kept_);

  await settled();
  await page.locator(".window.front .control.closes").click();
  await page.evaluate(() => {
    document.removeEventListener("click", window.stop, true);
    localStorage.removeItem("libreconta.certificate");
    const general = JSON.parse(localStorage.getItem("libreconta.general"));
    delete general.filing_counter;
    delete general.filing_receipts;
    localStorage.setItem("libreconta.general", JSON.stringify(general));
  });
  await page.unrouteAll({ behavior: "wait" });
  await go("Operații", "Articole contabile");
  await title("Articole contabile");
};
