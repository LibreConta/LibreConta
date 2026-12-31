// The link with SAGA C, on a copy of one of its databases. They are not in this repository:
// `SAGA_DB_DIR` says where they are, and `LIBRECONTA_ISQL` names a program that runs a script on
// one (e2e/firebird.sh). The program that is tested needs that variable too.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

export default async ({ page, screen, go, title, row, fill, click, settled, shot, asks, asked }) => {
  const { SAGA_DB_DIR: databases, LIBRECONTA_ISQL: isql } = process.env;
  if (!databases || !isql) return console.log("no SAGA_DB_DIR or LIBRECONTA_ISQL: the link with SAGA C was not tried");
  const place = mkdtempSync(join(tmpdir(), "saga-"));
  const file = join(place, "0001", "cont_baza.fdb");
  mkdirSync(join(place, "0001"));
  copyFileSync(join(databases, "tools-1", "0001.fdb"), file);
  const change = (script) => assert.doesNotMatch(execFileSync(isql, [file], { input: script }).toString(), /Statement failed/);
  const hash = () => createHash("sha256").update(readFileSync(file)).digest("hex");
  // Another company than the one that the takeover is tried with.
  change("UPDATE SOCIET SET CODF_S = '777777';\nCOMMIT;\n");

  const bridge = screen.locator(".bridge");
  const press = (name) => bridge.getByRole("button", { name }).click();
  const result = async (text) => {
    await bridge.locator(".result", { hasText: text }).waitFor({ timeout: 120000 });
    await settled();
  };
  const crossing = (side) => bridge.getByRole("list", { name: side });
  const [toSaga, fromSaga] = ["Din LibreConta în SAGA C", "Din SAGA C în LibreConta"];
  const open = async () => {
    await go("Administrare", "Preluare din SAGA C");
    await title("Preluare din SAGA C");
  };
  /** Takes the database over as a company with this name, and gives its code. */
  const taken = async (name, known) => {
    await open();
    await screen.locator('[name="place"]').fill(place);
    await click("Caut");
    await screen.getByLabel("Denumirea societății 0001").fill(name);
    if (known) await screen.getByLabel("Ce fac cu 0001").selectOption("");
    await screen.getByLabel("Preiau 0001").check();
    const work = () => click("Preiau societățile bifate");
    if (known) {
      await asks(work);
      asked(/există deja/);
    } else await work();
    const report = screen.locator(".taken", { hasText: name });
    await report.locator(".good", { hasText: "Balanța este egală" }).waitFor();
    return (await report.locator("h2").textContent()).slice(0, 4);
  };

  const code = await taken("Punte SRL", false);
  await asks(() => click("Lucrez cu societatea preluată"));
  asked(/au rămas diferențe față de SAGA C/);
  await page.locator("#firm", { hasText: "Punte SRL" }).waitFor();

  // Reading only: the database is not touched.
  await open();
  assert.equal(await bridge.getByLabel("Oprit").isChecked(), true);
  assert.equal(await bridge.getByRole("button", { name: "Sincronizez acum" }).isDisabled(), true);
  assert.equal(await bridge.locator('[name="link_file"]').inputValue(), file, "the database of the takeover is known");
  const before = hash();
  await bridge.getByLabel("Numai citire").check();
  await asks(() => press("Salvez legătura"));
  asked(/Legătura pornește de la ce este acum în SAGA C.*numai în LibreConta iese din registre și rămâne doar în arhiva/s);
  await result("Legătura este făcută");
  await press("Sincronizez acum");
  await result("Nu era nimic de trecut");
  assert.equal(hash(), before, "reading changes nothing in SAGA C");

  await bridge.getByLabel("Citire și scriere").check();
  await press("Salvez legătura");
  await result("Nu s-a schimbat nimic de la ultima sincronizare");

  // A partner and an entry go over.
  await go("Fișiere", "Furnizori");
  await title("Furnizori");
  await click("Adaug");
  await fill({ name: "Partener Nou SRL" });
  await click("Salvez");
  await row("Partener Nou SRL").waitFor();
  await go("Operații", "Articole contabile");
  await title("Articole contabile");
  await click("Adaug");
  await fill({ date: "2026-03-20", document: "PUNTE 1", debit: "628", credit: "5121", amount: "70" });
  await click("Salvez");
  await row("PUNTE 1").waitFor();
  await open();
  // Pressed at the lower edge of the window, the button still shows what it does: the running
  // message and then the answer stand over the bottom bar.
  const overBar = (selector) => screen.evaluate((root, sel) => root.querySelector(sel).getBoundingClientRect().bottom <= root.querySelector(":scope > .foot").getBoundingClientRect().top + 1, selector);
  const look = bridge.getByRole("button", { name: "Verific ce s-a schimbat" });
  await look.focus();
  await screen.evaluate((root) => {
    const button = [...root.querySelectorAll(".bridge button")].find((b) => b.textContent === "Verific ce s-a schimbat");
    root.scrollTop += button.getBoundingClientRect().bottom - root.querySelector(":scope > .foot").getBoundingClientRect().top + 2;
  });
  await page.keyboard.press("Enter");
  await bridge.locator(".working").waitFor();
  assert.equal(await overBar(".bridge .working"), true, "the running message is in sight");
  await result("La sincronizare vor trece");
  assert.equal(await overBar(".bridge .result > p"), true, "the answer is in sight");
  for (const text of ["Partener Nou SRL", "PUNTE 1"]) await crossing(toSaga).locator("li", { hasText: text }).first().waitFor();
  assert.equal(await crossing(fromSaga).count(), 0);
  assert.equal(hash(), before, "a look changes nothing");
  await shot("punte-verificat");
  await press("Sincronizez acum");
  await result("Sincronizarea s-a terminat în");
  assert.notEqual(hash(), before);

  // The database says the same as the books here.
  const other = await taken("Punte Citită SRL", true);
  const balance = (of) => page.evaluate(async (of_) => (await import("/ui.js")).call("GET", `/${of_}/trial-balance?from=2026-01-01&to=2026-12-31`), of);
  const [here, there] = [await balance(code), await balance(other)];
  assert.ok(JSON.stringify(here).length > 1000);
  assert.deepEqual(here, there);

  // The same entry changed on both sides waits for the user.
  await go("Operații", "Articole contabile");
  await title("Articole contabile");
  await row("PUNTE 1").click();
  await click("Modific");
  await fill({ amount: "80" });
  await click("Salvez");
  await row("80.00").waitFor();
  change("UPDATE REGISTRU SET SUMA = 90 WHERE NDP = 'PUNTE 1';\nCOMMIT;\n");
  await open();
  await press("Sincronizez acum");
  await result("Alegeți care rămâne");
  const sync = bridge.getByRole("button", { name: "Sincronizez acum" });
  assert.equal(await sync.isDisabled(), true, "each conflict needs an answer");
  // What the two hold now is read before the choice, each side under its column.
  const version = bridge.locator(".conflicts tr.version", { hasText: "Articol contabil" });
  const [ours, theirs] = [await version.locator("td").nth(0).textContent(), await version.locator("td").nth(1).textContent()];
  assert.match(ours, /628 = 5121 80\.00/);
  assert.match(theirs, /628 = 5121 90\.00/);
  assert.match(await version.locator("td").nth(1).locator("b").textContent(), /^90\.00/);
  const heads = await bridge.locator(".conflicts thead th").evaluateAll((all) => all.map((th) => th.getBoundingClientRect().x));
  const cells = await version.locator("td").evaluateAll((all) => all.map((td) => td.getBoundingClientRect().x));
  assert.ok(Math.abs(cells[0] - heads[1]) < 2 && Math.abs(cells[1] - heads[2]) < 2, "each version under its column");
  // A version that a side does not have reads as nothing; a paid document says what each choice does.
  const said = await page.evaluate(async () => {
    const { conflictTable } = await import("/saga.js");
    const conflict = (key, here, versions) => ({ key, what: key, here, there: "șters", versions });
    const report = { conflicts: [conflict("plata", "plătit", []), conflict("tert", "schimbat", [{ what: "Email", here: "a@b.ro", there: "" }, { what: "și încă 3", here: "", there: "" }])] };
    return conflictTable({ report, keep: {} }, () => {}).map((node) => node.textContent).join(" ");
  });
  assert.match(said, /documentul se scrie din nou în SAGA C.*se șterg de aici documentul și plata lui/);
  assert.match(said, /Emaila@b\.ronimic.*și încă 3/);
  if (process.env.SHOTS) {
    const size = page.viewportSize();
    for (const [name, scheme, width, height] of [["light", "light", 1366, 768], ["dark", "dark", 1366, 768], ["mic", "light", 1024, 700]]) {
      await page.setViewportSize({ width, height });
      await page.emulateMedia({ colorScheme: scheme });
      await bridge.locator(".conflicts").evaluate((node) => node.scrollIntoView({ block: "nearest" }));
      await shot(`punte-versiuni-${name}`);
    }
    await page.emulateMedia({ colorScheme: null });
    await page.setViewportSize(size);
  }
  // On the smallest screen nothing that the keyboard reaches stays under the bottom bar.
  const before_ = page.viewportSize();
  await page.setViewportSize({ width: 1024, height: 700 });
  const under = await screen.evaluate((root) => {
    const foot = root.querySelector(":scope > .foot");
    return [...root.querySelectorAll(".bridge :is(button, input):enabled")].filter((node) => {
      // Behind the bar, as a control is that has just come up from below.
      root.scrollTop += node.getBoundingClientRect().bottom - foot.getBoundingClientRect().bottom;
      node.focus();
      return node.getBoundingClientRect().bottom > foot.getBoundingClientRect().top + 1;
    }).map((node) => node.textContent || node.parentElement.textContent || node.name);
  });
  assert.deepEqual(under, []);
  await page.setViewportSize(before_);
  const conflict = bridge.locator("tbody tr", { hasText: "PUNTE 1" }).first();
  await conflict.getByLabel("Rămâne cea de aici").check();
  await conflict.getByLabel("Rămâne cea din SAGA C").check();
  assert.equal(await sync.isDisabled(), false);
  await shot("punte-conflict");
  await sync.click();
  await result("Sincronizarea s-a terminat în");
  await go("Operații", "Articole contabile");
  await title("Articole contabile");
  await row("PUNTE 1").filter({ hasText: "90.00" }).waitFor();

  await open();
  await bridge.getByLabel("Oprit").check();
  await press("Salvez legătura");
  await result("Legătura este oprită");
  assert.equal(await sync.isDisabled(), true);

  // The other parts find the companies as they were.
  for (const name of ["Punte Citită SRL", "Punte SRL"]) {
    await go("Administrare", "Configurare societăți");
    await title("Configurare societăți");
    await row(name).click();
    await asks(() => screen.getByRole("button", { name: "Șterg" }).click());
    asked(/Punte/);
    await page.locator("dialog.choose").getByRole("button", { name: "Configurare societăți" }).click();
    await title("Configurare societăți");
    assert.equal(await row(name).count(), 0);
  }
  rmSync(place, { recursive: true });
};
