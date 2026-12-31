// A colleague is added at the first try: everything about the password stands together, what is
// wrong is said beside its field, and no list on the screen belongs to somebody else.
import assert from "node:assert/strict";

export default async ({ page, screen, go, title, row, click, said, asked, login, questions }) => {
  const { keyboard } = page;
  const form = screen.locator(".form");
  const input = (name) => form.locator(`[name="${name}"]`);
  const focused = () => page.evaluate(() => document.activeElement.name ?? "");
  const fault = async (name, text) => {
    // A field of the row has no room under it: its words open the further fields.
    const cell = await form.locator(`.cell [name="${name}"]`).count();
    const home = cell ? form.locator(".extras") : form.locator("label", { has: page.locator(`[name="${name}"]`) });
    await home.locator(".fault", { hasText: text }).waitFor();
    assert.equal(await input(name).getAttribute("aria-invalid"), "true");
    assert.equal(await focused(), name, "the cursor waits in the field that is wrong");
  };
  const names = async () => (await screen.locator(".grid").first().locator("tbody tr").allInnerTexts()).join("|");

  await go("Administrare", "Utilizatori");
  await title("Utilizatori");
  // One that already exists, so that the lists below have an owner who is not an Admin.
  await click("Adaug");
  await input("name").fill("vechi");
  await click("Salvez");
  await said(/VECHI. Fără parolă nu se poate autentifica/);
  asked(/Fără parolă, VECHI nu se poate autentifica/);
  await screen.locator("h2", { hasText: "Opțiuni de meniu: VECHI" }).waitFor();
  assert.equal(await screen.locator('.user-rights [data-list="screens"]').first().isEnabled(), true);

  // A new one: nothing on the screen changes the old one any more.
  await click("Adaug");
  await screen.locator(".user-rights", { hasText: "după ce salvați utilizatorul nou" }).waitFor();
  assert.equal(await screen.locator(".user-rights input").count(), 0, "no tick of another user is in reach");
  const [first, second] = [await input("password").boundingBox(), await input("repeat").boundingBox()];
  assert.ok(Math.abs(first.y - second.y) < 4 && second.x - first.x - first.width < 160, "the two passwords stand side by side");
  await form.locator("fieldset.secret", { hasText: "Cel puțin 8 caractere, nu numai cifre" }).waitFor();

  // With the keyboard alone: the name, four Tabs over the names and the identity card, the passwords.
  await click("Salvez");
  await fault("name", "Câmpul „Utilizator” este obligatoriu");
  await keyboard.type("coleg");
  for (const name of ["last_name", "first_name", "identity", "password", "repeat"]) {
    await keyboard.press("Tab");
    assert.equal(await focused(), name, "Tab follows what the eye sees");
  }
  const attempt = async (password, repeat, field, text) => {
    await input("password").fill(password);
    await input("repeat").fill(repeat);
    await click("Salvez");
    await fault(field, text);
    assert.doesNotMatch(await names(), /COLEG/, "nothing is saved while something is wrong");
  };
  await attempt("scurta1", "scurta1", "password", "cel puțin 8 caractere");
  await attempt("1234567890", "1234567890", "password", "nu numai cifre");
  await attempt("parola-coleg", "", "repeat", "Repetați parola");
  await attempt("parola-coleg", "parola-colec", "repeat", "Nu este aceeași parolă");
  await form.locator("label", { hasText: "Arată parola" }).locator("input").check();
  assert.equal(await input("password").getAttribute("type"), "text", "the password can be looked at");
  await input("repeat").fill("parola-coleg");
  assert.equal(await form.locator(".fault").count(), 0, "a corrected field is no longer marked");
  await click("Salvez");
  await said("Salvat: COLEG");
  // The new user is the chosen one, and the lists below are his.
  await screen.locator("h2", { hasText: "Societăți: COLEG" }).waitFor();
  assert.equal(await row("COLEG").getAttribute("aria-selected"), "true");
  assert.equal(await screen.locator('.user-rights input:checked').count(), 0);

  await page.locator("#who").getByRole("button", { name: "Ieșire din cont" }).click();
  await login("coleg", "parola-coleg");
  await page.locator("#who", { hasText: "COLEG" }).waitFor();
  await page.locator("#who").getByRole("button", { name: "Ieșire din cont" }).click();
  await login("ADMIN", "parola-de-test");
  await go("Administrare", "Utilizatori");
  await title("Utilizatori");
  for (const name of ["COLEG", "VECHI"]) {
    await row(name).click();
    await click("Șterg");
    asked(new RegExp(`Ștergeți utilizatorul ${name}`));
    await row(name).waitFor({ state: "detached" });
  }
  // Leaving the account may have proposed an archive.
  questions.splice(0);

  { // review 51-users
    // What a tick means stands over each table, an Admin is told why they are grey, the rule of the
    // closed months stands by the type, and the password button says whose password it is.
    await go("Administrare", "Utilizatori");
    await title("Utilizatori");
    await row("ADMIN").click();
    const notes = screen.locator(".user-rights .note", { hasText: "Administratorul are acces la tot." });
    await notes.first().waitFor();
    assert.equal(await notes.count(), 2);
    await screen.getByRole("button", { name: "Schimb parola utilizatorului", exact: true }).waitFor();
    await click("Adaug");
    await form.locator(".note", { hasText: "Numai un utilizator Admin poate opera pe luni închise." }).waitFor();
    await form.locator("fieldset", { hasText: "Drepturi de operare" }).locator(".note", { hasText: "le are pe toate, mai puțin e-mail" }).waitFor();
    await input("name").fill("nouvenit");
    await click("Salvez");
    asked(/Fără parolă, NOUVENIT nu se poate autentifica/);
    const denied = screen.locator(".user-rights .note", { hasText: "Bifa înseamnă că utilizatorul NU are acces." });
    await screen.locator("h2", { hasText: "Societăți: NOUVENIT" }).waitFor();
    assert.equal(await denied.count(), 2);
    await row("NOUVENIT").click();
    await click("Șterg");
    asked(/Ștergeți utilizatorul NOUVENIT/);
    await row("NOUVENIT").waitFor({ state: "detached" });
    questions.splice(0);
  }
};
