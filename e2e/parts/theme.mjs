// The two themes: the switch, what the first start takes, the colours that can be read, and
// paper, which is the same in both.
import assert from "node:assert/strict";

/** The texts and pictures of a page that do not stand out from their ground, as WCAG counts it. */
export const unreadable = () => {
  const parse = (text) => { const n = text.match(/[\d.]+/g).map(Number); return [n[0], n[1], n[2], n[3] ?? 1]; };
  const over = (top, under) => [0, 1, 2].map((i) => top[i] * top[3] + under[i] * (1 - top[3])).concat(1);
  const ground = (node) => {
    const layers = [];
    for (let n = node; n; n = n.parentElement) {
      const colour = parse(getComputedStyle(n).backgroundColor);
      if (colour[3] > 0) layers.push(colour);
      if (colour[3] === 1) break;
    }
    return layers.reverse().reduce((under, top) => over(top, under), [255, 255, 255, 1]);
  };
  const light = (colour) => {
    const [r, g, b] = colour.map((v) => (v / 255 <= 0.03928 ? v / 255 / 12.92 : ((v / 255 + 0.055) / 1.055) ** 2.4));
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  const ratio = (a, b) => { const [x, y] = [light(a), light(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
  const seen = (node) => node.checkVisibility({ visibilityProperty: true, opacityProperty: true }) && !node.closest(":disabled, .sr, option");
  const found = [];
  let count = 0;
  const check = (node, least, what) => {
    count += 1;
    const under = ground(node);
    const measured = ratio(over(parse(getComputedStyle(node).color), under), under);
    if (measured < least) found.push(`${what}: ${measured.toFixed(2)}`);
  };
  const texts = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  for (let text; (text = texts.nextNode());) {
    const node = text.parentElement;
    if (text.data.trim() && seen(node) && !node.closest("svg") && parseFloat(getComputedStyle(node).fontSize) > 2) check(node, 4.5, text.data.trim().slice(0, 40));
  }
  for (const node of document.querySelectorAll("input:not([type=checkbox], [type=radio]), select, textarea")) if (seen(node)) check(node, 4.5, node.name);
  for (const node of document.querySelectorAll("svg.icon")) if (seen(node)) check(node, 3, `icon ${node.parentElement.title}`);
  return { count, found };
};

export default async ({ page, go, title, settled }) => {
  const theme = () => page.evaluate(() => document.documentElement.dataset.theme);
  const button = page.locator("#theme");
  if ((await theme()) === "dark") await button.click();
  assert.equal(await button.getAttribute("aria-label"), "Tema întunecată", "the switch says where it leads");

  // The first start takes the theme of the system; afterwards the choice counts.
  for (const colorScheme of ["dark", "light"]) {
    const context = await page.context().browser().newContext({ colorScheme });
    const first = await context.newPage();
    await first.goto(page.url());
    await first.locator("dialog.gate").waitFor();
    assert.equal(await first.evaluate(() => document.documentElement.dataset.theme), colorScheme);
    assert.deepEqual((await first.evaluate(unreadable)).found, [], `the login in ${colorScheme}`);
    await first.locator("dialog.gate .theme").click();
    assert.notEqual(await first.evaluate(() => document.documentElement.dataset.theme), colorScheme, "the login has a switch too");
    await context.close();
  }

  const screens = [["Operații", "Intrări"], ["Operații", "Ieșiri"], ["Operații", "Articole contabile"], ["Operații", "Închidere lună"], ["Fișiere", "Salariați"], ["Situații", "Bilanț"], ["Administrare", "Configurare societăți"]];
  for (const dark of [true, false]) {
    if (((await theme()) === "dark") !== dark) await button.click();
    assert.equal(await page.evaluate(() => localStorage.getItem("libreconta.theme")), dark ? "dark" : "light", "the choice is kept");
    for (const [menu, item] of screens) {
      await go(menu, item);
      await settled();
      const read = await page.evaluate(unreadable);
      assert.ok(read.count > 60, `${item}: the measure saw the screen`);
      assert.deepEqual(read.found, [], `${item}, ${await theme()}`);
    }
  }
  // The measure is not blind: a grey text on grey is found.
  const planted = await page.evaluate(`(() => {
    const node = document.body.appendChild(Object.assign(document.createElement("p"), { textContent: "gri pe gri" }));
    node.style.cssText = "position:fixed;top:0;color:rgb(130,130,130);background:rgb(170,170,170)";
    const read = (${unreadable})();
    node.remove();
    return read.found;
  })()`);
  assert.equal(planted.length, 1, "the planted text is found, and only that");

  // The other pages of the program follow, and a new one starts in the chosen theme.
  await button.click();
  const other = await page.context().newPage();
  await other.goto(page.url());
  assert.equal(await other.evaluate(() => document.documentElement.dataset.theme), "dark");
  await button.click();
  await other.waitForFunction(() => document.documentElement.dataset.theme === "light");
  // The companies to choose from stand over the page: the switch behind them still works.
  await other.locator("dialog.choose").waitFor();
  const { x, y, width, height } = await other.locator("#theme").boundingBox();
  for (const wanted of ["dark", "light"]) {
    await other.mouse.click(x + width / 2, y + height / 2);
    assert.equal(await other.evaluate(() => document.documentElement.dataset.theme), wanted, "the switch behind an open question");
  }
  await other.mouse.click(x - 200, y + height / 2);
  assert.equal(await other.evaluate(() => document.documentElement.dataset.theme), "light", "a click beside it does nothing");
  await other.close();

  // A page to be printed has the same colours in both, on the screen and for the printer.
  const paper = () => page.evaluate(async () => {
    const { el } = await import("/ui.js");
    const made = [];
    // As `toPrinter` does it: the sheet stands alone on the page.
    const printed = matchMedia("print").matches;
    document.body.classList.toggle("printing", printed);
    for (const holder of [el("div", { class: "sheet" }, el("div", { class: "paper" })), el("div", { class: "sheet" })].map((sheet) => sheet.firstElementChild ?? sheet)) {
      holder.append(el("h2", {}, "Titlu"), el("table", {}, el("thead", {}, el("tr", {}, el("th", {}, "Cap"))), el("tbody", {}, el("tr", { class: "total" }, el("td", {}, "1.00")), el("tr", {}, el("td", { class: "bad" }, "2.00")))));
      const sheet = holder.closest(".sheet");
      document.body.append(sheet);
      for (const node of [holder, ...holder.querySelectorAll("*")]) {
        const { color, backgroundColor, borderBottomColor } = getComputedStyle(node);
        const { left, top, width, height } = node.getBoundingClientRect();
        // On the screen a page has a margin of its own in the dark; on paper nothing may move.
        made.push([node.localName, color, node === holder ? "" : backgroundColor, borderBottomColor, ...(printed ? [left, top, width, height] : [])].join(" "));
      }
      sheet.remove();
    }
    document.body.classList.remove("printing");
    return made;
  });
  for (const media of ["screen", "print"]) {
    await page.emulateMedia({ media });
    const inLight = await paper();
    await page.evaluate(() => { document.documentElement.dataset.theme = "dark"; });
    assert.deepEqual(await paper(), inLight, `paper is paper, ${media}`);
    if (media === "print") assert.ok(inLight.some((line) => /^td .* [1-9][\d.]*$/.test(line)), "the printed cells have a place and a size");
    await page.evaluate(() => { document.documentElement.dataset.theme = "light"; });
  }
  await page.emulateMedia({ media: null });
  await go("Operații", "Articole contabile");
  await title("Articole contabile");
};
