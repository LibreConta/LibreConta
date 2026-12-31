// The two screens that the accounting fixes changed: the warning of D394 for an invoice with
// receipt beside the till, and the history of a record that took over a merged one. What
// it adds is in May and is deleted again, so the other parts see the same books.
export default async ({ page, screen, go, title, row, fill, click, said, settled, asked }) => {
  const made = await page.evaluate(async () => {
    const { book } = await import("/ui.js");
    const partner = (kind, name) => book("POST", `/${kind}`, { name, country: "RO" });
    const kept = await partner("suppliers", "Dublura Unu SRL");
    const twin = await partner("suppliers", "Dublura Doi SRL");
    const client = await partner("customers", "Client Bon SRL");
    const documents = [];
    for (const [type, number] of [["f", "9001"], ["B", "9002"]]) {
      const { id } = await book("POST", "/documents", { direction: "out", type, number, partner: client.id, date: "2026-05-04" });
      await book("POST", `/documents/${id}/lines`, { name: "Serviciu", unit: "buc", rate: "21", quantity: "1", price: "10", account: "704" });
      await book("POST", "/documents/validation", { ids: [id] });
      documents.push(id);
    }
    return { kept: kept.code, twin: twin.code, keptId: kept.id, client: client.id, documents };
  });

  await go("Situații", "Jurnale de cumpărări / vânzări");
  await title("Jurnale de cumpărări / vânzări");
  await click("D394");
  await screen.locator('.bar [name="month"]').fill("2026-05");
  await settled();
  await screen.locator("p.bad", { hasText: "tip f" }).waitFor();

  await go("Administrare", "Întreținere BD");
  await click("Modificare coduri");
  await fill({ from: made.twin, to: made.kept }, screen.locator("form"));
  await click("Execută");
  await said("Codul a fost modificat");
  asked(/se șterge/);

  await go("Fișiere", "Furnizori");
  await title("Furnizori");
  await row("Dublura Unu SRL").click();
  await settled();
  await page.locator(".window.front .titlebar .title").click();
  await page.keyboard.press("Insert");
  await page.locator("td", { hasText: `(cod ${made.twin})` }).first().waitFor();
  await page.keyboard.press("Escape");

  await page.evaluate(async ({ keptId, client, documents }) => {
    const { book } = await import("/ui.js");
    for (const id of documents) {
      await book("POST", `/documents/${id}/devalidation`, { delete_payments: true });
      await book("DELETE", `/documents/${id}`);
    }
    await book("DELETE", `/customers/${client}`);
    await book("DELETE", `/suppliers/${keptId}`);
  }, made);
};
