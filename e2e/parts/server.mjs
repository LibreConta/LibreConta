// "Client-Server": the network of the firm opens and closes at once, what is wrong is said beside
// its field, and the second step at sign-in is started with the code of a phone.
import assert from "node:assert/strict";
import { createHmac } from "node:crypto";

/** The code that a phone shows now (RFC 6238), made here on its own. */
const phone = (secret, later = 0) => {
  const bits = [...secret.replace(/\s/g, "")].map((c) => "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567".indexOf(c).toString(2).padStart(5, "0")).join("");
  const key = Buffer.from(bits.match(/.{8}/g).map((b) => parseInt(b, 2)));
  const step = Buffer.alloc(8);
  step.writeBigInt64BE(BigInt(Math.floor(Date.now() / 30000) + later));
  const mac = createHmac("sha1", key).update(step).digest();
  return String((mac.readUInt32BE(mac[19] & 15) & 0x7fffffff) % 1e6).padStart(6, "0");
};

export default async ({ page, screen, go, title, click, said, asks, asked, login, shot }) => {
  const input = (name) => screen.locator(`.form.server [name="${name}"]:visible`);
  const fault = async (name, text) => {
    await screen.locator(".form.server label", { has: page.locator(`[name="${name}"]`) }).locator(".fault", { hasText: text }).waitFor();
    assert.equal(await page.evaluate(() => document.activeElement.name), name);
  };
  const reach = (text) => screen.locator(".pick", { hasText: text }).click();
  await go("Administrare", "Întreținere BD");
  await title("Întreținerea bazei de date");
  await click("Client-Server");
  await screen.locator(".form.server").waitFor();
  assert.equal(await screen.locator(".pick", { hasText: "Numai acest calculator" }).locator("input").isChecked(), true);
  assert.equal(await input("bind").count() + await input("names").count(), 0, "what is not chosen is out of sight");

  // The internet needs a name and the terms; nothing is sent before.
  await reach("Și din internet");
  await click("Salvez");
  await fault("names", "este obligatoriu");
  await input("names").fill("conta.firma.local");
  await click("Salvez");
  await fault("agreed", "bifați „Accept termenii");
  await screen.locator("[name=agreed]").check();
  await click("Salvez");
  await said(/„conta.firma.local” nu este unul/);
  await shot("server-internet");
  // The example for the proxy carries what was typed.
  await reach("Un proxy din față");
  await screen.locator("summary", { hasText: "nginx" }).click();
  assert.match(await screen.locator(".to-copy textarea").last().inputValue(), /server_name conta\.firma\.local;[^]*127\.0\.0\.1:7341;/);

  // The network of the firm: it answers at once, without a new start.
  await reach("Rețeaua firmei");
  await click("Salvez");
  await said(/Programul răspunde la http:\/\//);
  await screen.locator("p", { hasText: "Pe celelalte calculatoare deschideți" }).waitFor();
  await click("Verific legătura");
  await screen.locator(".tried .good, .tried .unsure").first().waitFor();
  assert.match(await screen.locator(".grid tbody").innerText(), /ADMIN \(dumneavoastră\)\s+acest calculator/);
  await shot("server");
  await reach("Numai acest calculator");
  await click("Salvez");
  await said(/numai acestui calculator/);

  // On Windows the firewall is in the way: the page gives the command with the ports that are chosen.
  const firewall = screen.locator(".firewall:visible");
  await reach("Rețeaua firmei");
  assert.equal(await firewall.count(), 0, "this computer has no firewall of Windows");
  await reach("Numai acest calculator");
  await click("Salvez");
  await said(/numai acestui calculator/);
  await page.route("**/api/maintenance/service", async (route) => {
    const real = await (await route.fetch()).json();
    await route.fulfill({ json: { ...real, kind: "windows" } });
  });
  await click("Client-Server");
  await screen.getByRole("button", { name: "Pornește cu calculatorul" }).waitFor();
  assert.equal(await firewall.count(), 0, "nobody else is let in");
  await reach("Rețeaua firmei");
  const command = () => firewall.locator("textarea").inputValue();
  assert.equal(await command(), `netsh advfirewall firewall add rule name="LibreConta" dir=in action=allow protocol=TCP localport=${new URL(page.url()).port} profile=private,domain`);
  await input("port").fill("8080");
  await input("port").blur();
  assert.match(await command(), /localport=8080 /);
  await shot("server-firewall");
  await reach("Și din internet");
  assert.match(await command(), /localport=443,80 /);
  await page.unroute("**/api/maintenance/service");
  await reach("Numai acest calculator");
  await click("Salvez");
  await said(/numai acestui calculator/);

  // The second step, with the phone made here.
  await page.locator("#who button", { hasText: "Contul meu" }).click();
  const dialog = page.locator("dialog.account");
  await dialog.getByRole("button", { name: "Pornesc pasul al doilea" }).click();
  await dialog.locator("svg.square path").waitFor();
  await dialog.locator("summary").click();
  const secret = (await dialog.locator("code").innerText()).replace(/\s/g, "");
  await shot("pasul-al-doilea");
  await dialog.locator("[name=code]").fill("123");
  await dialog.getByRole("button", { name: "Confirm" }).click();
  await said(/nu este cel de pe telefon/);
  await dialog.locator("[name=code]").fill(phone(secret));
  await dialog.getByRole("button", { name: "Confirm" }).click();
  const spare = (await dialog.locator(".spare").innerText()).trim().split("\n");
  assert.equal(spare.length, 8);
  await dialog.getByRole("button", { name: "Le-am notat" }).click();
  await dialog.locator("p", { hasText: "Coduri de rezervă rămase: 8" }).waitFor();
  await dialog.getByRole("button", { name: "Închid" }).click();

  // At the next sign-in the password alone is not enough.
  await page.locator("#who button", { hasText: "Ieșire din cont" }).click();
  const gate = page.locator("dialog.gate");
  await gate.locator("[name=name]").fill("ADMIN");
  await gate.locator("[name=password]").fill("parola-de-test");
  assert.equal(await gate.locator("[name=second]").isVisible(), false);
  await gate.locator("button.main").click();
  await gate.locator("[name=second]").waitFor();
  await gate.locator("[name=second]").fill("000 000");
  await gate.locator("button.main").click();
  await gate.locator("[role=alert]", { hasText: "Codul nu este bun" }).waitFor();
  await shot("intrare-cu-cod");
  await gate.locator("[name=second]").fill(spare[2]);
  await gate.locator("button.main").click();
  await gate.waitFor({ state: "detached" });
  const firms = page.locator("dialog.choose");
  await firms.locator("tbody tr", { hasText: "Exemplu SRL" }).first().click();
  await firms.getByRole("button", { name: "Accept" }).click();
  await firms.waitFor({ state: "detached" });
  await page.locator("#who button", { hasText: "Contul meu" }).click();
  await dialog.locator("p", { hasText: "Coduri de rezervă rămase: 7" }).waitFor();
  await dialog.locator("form [name=password]").last().fill("parola-de-test");
  await dialog.getByRole("button", { name: "Opresc pasul al doilea" }).click();
  await dialog.getByRole("button", { name: "Pornesc pasul al doilea" }).waitFor();
  await dialog.getByRole("button", { name: "Închid" }).click();
};
