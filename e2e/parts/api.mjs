// The programs outside: a key made on the screen, a whole month made with it alone that equals the
// same month made on the screens, an assistant whose requests a person approves, and the page that
// describes the API.
import assert from "node:assert/strict";

export default async ({ page, screen, go, title, click, said, row, fill, pick, settled, shot }) => {
  const origin = new URL(page.url()).origin;
  const { randomUUID } = await import("node:crypto");
  /** A program outside: nothing but its key. */
  const outside = (key) => async (method, path, body, more = {}) => {
    const response = await fetch(`${origin}${path}`, { method, headers: { Authorization: `Bearer ${key}`, ...(body === undefined ? {} : { "Content-Type": "application/json", ...(method === "POST" ? { "Idempotency-Key": randomUUID() } : {}) }), ...more }, body: body === undefined ? undefined : JSON.stringify(body) });
    const data = await response.json().catch(() => null);
    // The program asks; the test answers yes, as a person does on the screens.
    if (response.status === 409 && data?.key) return outside(key)(method, path, body, { ...more, Confirmed: [more.Confirmed, data.key].filter(Boolean).join() });
    return { status: response.status, data };
  };
  const secretOf = async () => {
    const dialog = page.locator("dialog.secret-key");
    const secret = await dialog.locator(".to-copy input").first().inputValue();
    await dialog.getByRole("button", { name: "Am copiat-o" }).click();
    return secret;
  };
  const newFirm = async (name) => {
    await go("Administrare", "Configurare societăți");
    await title("Configurare societăți");
    await click("Adaug");
    await fill({ name, tax_code: "1235" });
    await click("Salvez");
    await title("Preluare date contabile");
    return (await page.locator("#firm").innerText()).slice(0, 4);
  };
  const byApi = await newFirm("Luna prin API SRL");

  // The key: every right, but only for this company.
  await go("Administrare", "Acces API");
  await title("Acces API");
  await click("Adaug o cheie");
  await click("Salvez");
  await screen.locator(".fault", { hasText: "Câmpul „Numele programului care o folosește” este obligatoriu" }).waitFor();
  await fill({ name: "Programul de probă" });
  for (const box of ["add", "modify", "delete", "validate", "devalidate", "pay"]) await screen.locator(`.form [name="${box}"]`).check();
  await screen.locator(`.form [data-company="${byApi}"]`).check();
  await fill({ per_minute: "5000" });
  await click("Salvez");
  const programKey = await secretOf();
  const api = outside(programKey);
  await row("Programul de probă").waitFor();
  await shot("acces-api");
  // A name is a text here, whatever stands in it, and the secret of an address is shown once.
  const named = '<img src="x" id="rau" onerror="window.rau = 1">';
  await click("Adaug o cheie");
  await fill({ name: named });
  await click("Salvez");
  await secretOf();
  await row(named).waitFor();
  await click("Adaug o adresă");
  await fill({ name: `${named} 2`, url: "https://93.184.216.34/mesaje" });
  await screen.locator('.form [name="month.closed"]').check();
  await click("Salvez");
  assert.match(await secretOf(), /^whsec_/);
  await row(`${named} 2`).waitFor();
  assert.deepEqual(await page.evaluate(() => [document.querySelectorAll("#rau").length, window.rau ?? 0]), [0, 0]);
  // Gone before anything could be sent there.
  const left = await page.evaluate(async () => {
    const { api } = await import("/auth.js");
    for (const { id } of (await api("GET", "/api/automation/webhooks")).webhooks) await api("DELETE", `/api/automation/webhooks/${id}`);
    return (await api("GET", "/api/automation/webhooks")).webhooks.length;
  });
  assert.equal(left, 0);
  const good = async (...request) => {
    const { status, data } = await api(...request);
    assert.equal(status, 200, `${request[0]} ${request[1]}: ${JSON.stringify(data)}`);
    return data;
  };
  assert.deepEqual((await good("GET", "/api/v1/companies")).data.map((c) => c.code), [byApi]);
  assert.equal((await api("GET", "/api/v1/companies/0001/accounts")).status, 403);

  // The month, as one list of what happens. Each way does it by its own means.
  const month = {
    supplier: "Furnizor Lună SRL", customer: "Client Lună SRL", warehouse: "Depozit lună", item: "Marfă lună",
    purchase: { number: "FL 1", date: "2026-01-08", quantity: "10", price: "50", rate: "21" },
    service: { number: "FL 2", date: "2026-01-09", name: "Chirie", account: "612", price: "300", rate: "21" },
    sale: { date: "2026-01-20", quantity: "4", price: "90", rate: "21" },
    entry: { date: "2026-01-25", document: "NC 1", debit: "6588", credit: "462", amount: "17.35", explanation: "Diverse" },
  };

  // 1. Through the API alone.
  const book = `/api/v1/companies/${byApi}`;
  await good("POST", `${book}/opening/validation`, { month: "2026-01" });
  const supplier = await good("POST", `${book}/suppliers`, { name: month.supplier, country: "RO", tax_code: "" });
  const customer = await good("POST", `${book}/customers`, { name: month.customer, country: "RO", tax_code: "" });
  const warehouse = await good("POST", `${book}/warehouses`, { name: month.warehouse, kind: "quantity" });
  const types = (await good("GET", `${book}/item-types`)).data;
  const goods = types.find((t) => /m[ăa]rf/i.test(t.name));
  const item = await good("POST", `${book}/items`, { name: month.item, unit: "buc", vat: month.sale.rate, item_type: goods.code, price: month.sale.price });
  const lineOf = async (line, price = line.price) => {
    const sums = await good("GET", `${book}/line-amounts?quantity=${line.quantity ?? 1}&price=${price}&rate=${line.rate}`);
    return { ...line, quantity: line.quantity ?? "1", price, ...sums };
  };
  const documents = [];
  const documentOf = async (head, line) => {
    const made = await good("POST", `${book}/documents`, head);
    // The same wrong line is told with its field, and keeps nothing.
    const wrong = await api("POST", `${book}/documents/${made.id}/lines`, { ...line, rate: "x" });
    assert.ok(wrong.status === 422 && wrong.data.fields[0].field, JSON.stringify(wrong));
    await good("POST", `${book}/documents/${made.id}/lines`, line);
    documents.push(made.id);
    return made.id;
  };
  const stockLine = (sums) => ({ ...sums, item: item.id, item_type: goods.code, warehouse: warehouse.id, name: month.item, unit: "buc" });
  const bought = await documentOf({ direction: "in", number: month.purchase.number, partner: supplier.id, date: month.purchase.date }, stockLine(await lineOf({ quantity: month.purchase.quantity, price: month.purchase.price, rate: month.purchase.rate })));
  await documentOf({ direction: "in", number: month.service.number, partner: supplier.id, date: month.service.date }, { ...(await lineOf({ quantity: "1", price: month.service.price, rate: month.service.rate })), name: month.service.name, account: month.service.account });
  const sold = await documentOf({ direction: "out", number: "L 1", partner: customer.id, date: month.sale.date }, stockLine(await lineOf({ quantity: month.sale.quantity, price: month.sale.price, rate: month.sale.rate })));
  const trial = await api("POST", `${book}/documents/validation`, { ids: documents }, { "Check-Only": "true" });
  assert.deepEqual(trial.data, { checked: true });
  assert.equal((await good("GET", `${book}/documents/${sold}`)).document.validated, false, "a trial validates nothing");
  await good("POST", `${book}/documents/validation`, { ids: documents });
  for (const [id, account, date] of [[bought, "5121", "2026-01-15"], [sold, "5311", "2026-01-22"]]) {
    const { document } = await good("GET", `${book}/documents/${id}`);
    await good("POST", `${book}/documents/${id}/payment`, { account, date, number: `P${id}`, amount: document.unpaid });
  }
  await good("POST", `${book}/entries`, month.entry);
  const close = async () => {
    for (const step of ["stock", "discharge", "vat", "depreciation", "tax", "result", "month"]) {
      const { closing: now } = await good("GET", `${book}/state`);
      const due = { stock: now.stock_due && !now.stock_done, discharge: now.discharge_due && !now.discharge_done, vat: now.vat_due && !now.vat_done, depreciation: now.depreciation_due && !now.depreciation_done, tax: false, result: now.result_due && !now.result_done, month: true }[step];
      if (due) await good("POST", `${book}/closing/${step}`, {});
    }
  };
  await close();
  assert.equal((await good("GET", `${book}/state`)).closing.month, "2026-02", "the month is closed");

  // 2. The same on the screens.
  await newFirm("Luna pe ecrane SRL");
  await screen.locator('input[name="month"]').fill("2026-01");
  await screen.locator('input[name="month"]').press("Tab");
  await settled();
  await click("Validare");
  await settled();
  const add = async (menu, heading, values) => {
    await go("Fișiere", menu);
    await title(heading);
    await click("Adaug");
    await fill(values);
    await click("Salvez");
    await row(values.name).waitFor();
  };
  await add("Furnizori", "Furnizori", { name: month.supplier });
  await add("Clienți", "Clienți", { name: month.customer });
  await add("Gestiuni", "Gestiuni", { name: month.warehouse });
  await add("Articole", "Articole", { name: month.item, unit: "buc", price: month.sale.price });
  const january = async () => {
    await screen.locator('.bar [name="to"]').count();
    await page.evaluate(async () => {
      const { app, hooks } = await import("/ui.js");
      [app.from, app.to] = ["2026-01-01", "2026-01-31"];
      hooks.entered?.();
    });
  };
  await january();
  const paper = async (menu, partner, head, lines) => {
    await go("Operații", menu);
    await title(menu);
    await click("Adaug");
    if (head.number) await fill({ number: head.number });
    await pick("partner", `00001 ${partner}`);
    await fill({ date: head.date });
    await click("Salvez");
    await said(/^Documentul .* a fost salvat/);
    for (const line of lines) {
      await click("Adaug linie");
      if (line.item) {
        await pick("item_type", "01 Mărfuri");
        await pick("warehouse", `0001 ${month.warehouse}`);
        await pick("item", `00000001 ${month.item}`);
      } else await fill({ name: line.name, account: line.account });
      await fill({ quantity: line.quantity ?? "1" });
      await fill({ price: line.price });
      await screen.locator('.form [name="price"]').press("Tab");
      await settled();
      await click("Salvez");
      await said("Linia a fost salvată");
    }
    await click("Validez");
    await said(/^Validat$/);
  };
  const pay = async (account, date) => {
    await click(account === "5311" ? "Încasare" : "Plată");
    await fill({ account, number: "P", date });
    await click("Salvez");
    await said("Înregistrat");
  };
  await paper("Intrări", month.supplier, month.purchase, [{ item: true, ...month.purchase }]);
  await pay("5121", "2026-01-15");
  await paper("Intrări", month.supplier, month.service, [month.service]);
  await paper("Ieșiri", month.customer, month.sale, [{ item: true, ...month.sale }]);
  await pay("5311", "2026-01-22");
  await go("Operații", "Articole contabile");
  await title("Articole contabile");
  await click("Adaug");
  await fill(month.entry);
  await click("Salvez");
  await row("NC 1").waitFor();
  await go("Operații", "Închidere lună");
  await title("Închidere lună Ianuarie 2026");
  for (;;) {
    const next = screen.locator(".steps > div", { has: page.locator("small", { hasText: /^De validat$/ }) }).first();
    if (!await next.count()) break;
    const name = (await next.locator(":scope > :first-child").innerText()).split("\n")[0];
    await next.getByRole("button", { name: "Validez", exact: true }).click();
    await screen.locator(".steps > div", { hasText: name }).locator("small", { hasText: /^Validat$/ }).waitFor();
  }
  await screen.getByRole("button", { name: "Validare închidere lună", exact: true }).click();
  await title("Închidere lună Februarie 2026");

  // 3. Account by account, both months are the same, and so are the VAT return and the stock.
  const seen = async (code, path) => page.evaluate(async ([code, path]) => (await import("/ui.js")).call("GET", `/${code}${path}`), [code, path]);
  const byHand = (await page.locator("#firm").innerText()).slice(0, 4);
  const plain = (rows) => rows.map(({ account, name, ...sums }) => [account, name, JSON.stringify(sums)]);
  const [screens, program] = [await seen(byHand, "/trial-balance?from=2026-01-01&to=2026-01-31"), await good("GET", `${book}/trial-balance?from=2026-01-01&to=2026-01-31`)];
  assert.ok(screens.rows.length > 12 && screens.balanced);
  assert.deepEqual(plain(program.rows), plain(screens.rows));
  assert.deepEqual(program.totals, screens.totals);
  for (const path of ["/d300/2026-01", "/stock/current", "/vat-journal/in?from=2026-01-01&to=2026-01-31"]) {
    const without = (value) => JSON.parse(JSON.stringify(value, (key, v) => (["id", "document", "number"].includes(key) ? undefined : v)));
    const [a, b] = [await seen(byHand, path), await good("GET", `${book}${path}`)];
    assert.deepEqual(without(b.data ?? b), without(a), path);
  }

  // The page that describes all this.
  const docs = await page.context().newPage();
  await docs.goto(`${origin}/api/v1/docs`);
  await docs.locator("details").first().waitFor();
  await docs.locator("input[type=search]").fill("trial balance");
  await docs.locator("details", { hasText: "/trial-balance" }).first().locator("summary").click();
  await docs.locator("details[open] pre", { hasText: "Authorization: Bearer" }).waitFor();
  await docs.locator("details[open] code", { hasText: "rows[].account" }).first().waitFor();
  if (process.env.SHOTS) await docs.screenshot({ path: `${process.env.SHOTS}/api-docs.png` });
  await docs.close();

  // 4. An assistant: it reads, prepares, and asks; the person decides on the screen.
  await go("Administrare", "Asistenți AI");
  await title("Asistenți AI");
  await click("Adaug un asistent");
  await fill({ name: "Claude de probă" });
  for (const box of ["add", "validate"]) await screen.locator(`.form [name="${box}"]`).check();
  await click("Salvez");
  const lines = page.locator("dialog.secret-key");
  await lines.locator("textarea", { hasText: "" }).first().waitFor();
  const copied = await lines.locator(".to-copy :is(input, textarea)").evaluateAll((all) => all.map((node) => node.value));
  assert.ok(copied.some((c) => c.startsWith("claude mcp add libreconta")) && copied.some((c) => c.includes("[mcp_servers.libreconta]")), copied.join("\n"));
  await shot("asistent-cheie");
  const claude = await secretOf();
  const tool = async (name, args) => {
    const answer = await outside(claude)("POST", "/mcp", { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: args } });
    return JSON.parse(answer.data.result.content.at(-1).text);
  };
  const owed = await tool("unpaid", { company: byHand, direction: "in", on: "2026-02-28" });
  assert.equal(owed.partners[0].partner_name, month.supplier);
  const draft = await tool("add_document", { company: byHand, direction: "in", partner: owed.partners[0].partner, number: "AI 1", date: "2026-02-03", lines: [{ name: "Curent electric", account: "6051", quantity: 1, price: "80", rate: "21" }] });
  assert.equal(draft.draft.document.total, "96.80", JSON.stringify(draft));
  const waiting = await tool("ask_validation", { company: byHand, ids: [draft.draft.document.id], reason: "Factura de curent pe februarie" });
  assert.ok(waiting.waiting, JSON.stringify(waiting));
  await go("Operații", "Articole contabile");
  await page.evaluate(async () => (await import("/ui.js")).refresh());
  await page.locator("#links button", { hasText: "De aprobat (1)" }).click();
  await title("De aprobat");
  await screen.locator(".asked li", { hasText: "Intrare AI 1 din 03.02.2026, Furnizor Lună SRL, total 96.80" }).waitFor();
  await screen.locator(".asked", { hasText: "Factura de curent pe februarie" }).locator("summary").click();
  await shot("de-aprobat");
  await click("Aprob");
  await said(/^S-a făcut/);
  await screen.locator("p.empty", { hasText: "Nu așteaptă nimic" }).waitFor();
  assert.equal((await tool("my_requests", {}))[0].state, "approved");
  const [done] = (await seen(byHand, "/documents?direction=in&from=2026-02-01&to=2026-02-28"));
  assert.ok(done.validated && done.number === "AI 1");

  // 5. The network of the firm without HTTPS: the key works at the door of the office, and both
  // pages say its address and what that costs. Another port keeps the door of this computer open.
  const { createServer } = await import("node:net");
  const port = await new Promise((resolve) => {
    const probe = createServer().listen(0, () => {
      const free = probe.address().port;
      probe.close(() => resolve(free));
    });
  });
  const reach = (change) => page.evaluate(async (change) => {
    const { api } = await import("/auth.js");
    const { settings } = await api("GET", "/api/maintenance/network");
    return api("PUT", "/api/maintenance/network", { ...settings, ...change });
  }, change);
  const open = async (menu) => {
    await go("Administrare", menu);
    await title(menu);
  };
  const { address } = await reach({ bind: "all", port });
  try {
    const plain = await fetch(`http://127.0.0.1:${port}/api/v1/companies`, { headers: { Authorization: `Bearer ${programKey}` } });
    assert.equal(plain.status, 200);
    for (const [menu, path] of [["Acces API", "/api/v1"], ["Asistenți AI", "/mcp"]]) {
      await open(menu);
      await screen.locator("p.note", { hasText: `${address}${path}` }).filter({ hasText: "cheia circulă neprotejată" }).waitFor();
      await shot(`adresa-din-retea${path.replaceAll("/", "-")}`);
    }
  } finally {
    await reach({ bind: "own", port: 0 });
  }
  await open("Acces API");
  assert.equal(await screen.locator("p.note", { hasText: "neprotejată" }).count(), 0, "no address when the door is shut");
};
