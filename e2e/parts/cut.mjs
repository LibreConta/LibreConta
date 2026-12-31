// No text is cut without a way to read it: every window is opened, also while a record is added,
// and each text must fit its box, or end in an ellipsis with a tooltip, or be reached by scrolling.
import assert from "node:assert/strict";

/** The windows that must have no cut text; what the others have is only told. */
const kept = ["companyInfo", "autoAccounts", "numbering", "maintenance", "importData", "reminders", "branches", "statements", "saft", "shareholders", "dashboards",
  "vehicles", "perDiem", "workNorms", "orderStatus", "cheques", "chequeReport"];

/** What of the window in front does not fit. Runs in the page. */
function cutTexts() {
  const root = document.querySelector("dialog[open]") ?? document.querySelector(".window.front");
  if (!root) return [];
  const found = new Set();
  // A pixel wide is what only the screen readers get, as the hidden title of a window.
  const seen = (node) => node.checkVisibility({ visibilityProperty: true, opacityProperty: true }) && node.getBoundingClientRect().width > 1;
  const what = (node) => node.getAttribute("name") || node.getAttribute("aria-label") || node.closest("label")?.firstChild?.textContent || node.className || node.tagName;
  const tell = (node, text, how) => found.add(`${node.tagName.toLowerCase()} ${String(what(node)).trim().slice(0, 40)}: "${text.trim().replace(/\s+/g, " ").slice(0, 60)}" ${how}`);
  /** An ellipsis says that there is more, a tooltip says what. */
  const excused = (node, text) => getComputedStyle(node).textOverflow === "ellipsis" && node.closest("[title]")?.title.includes(text.trim());
  const ruler = document.createElement("canvas").getContext("2d");
  for (const node of root.querySelectorAll("input, select")) {
    if (!seen(node) || node.matches(".under, .sr, [type=checkbox], [type=radio], [type=file], [type=date], [type=month]")) continue;
    const style = getComputedStyle(node);
    if (node.tagName === "SELECT") {
      const chosen = node.selectedOptions[0];
      if (!chosen?.text) continue;
      // How wide the list would be with its chosen entry alone.
      const copy = node.cloneNode(false);
      copy.removeAttribute("name");
      copy.append(chosen.cloneNode(true));
      copy.style.cssText = `position: absolute; visibility: hidden; width: auto; min-width: 0; max-width: none; font: ${style.font}; padding: ${style.padding}`;
      node.after(copy);
      if (copy.offsetWidth > node.offsetWidth + 1 && !excused(node, chosen.text)) tell(node, chosen.text, `${copy.offsetWidth} in ${node.offsetWidth}`);
      copy.remove();
      continue;
    }
    const text = node.value || node.placeholder;
    if (!text) continue;
    ruler.font = style.font;
    const [wide, room] = [ruler.measureText(text).width, node.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight)];
    if (wide > room + 1 && !excused(node, text)) tell(node, text, `${Math.round(wide)} in ${Math.round(room)}`);
  }
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let text = walker.nextNode(); text; text = walker.nextNode()) {
    const holder = text.parentElement;
    if (!text.data.trim() || !seen(holder) || holder.closest("option, select, .sr, svg, [popover]:not(:popover-open)")) continue;
    const range = document.createRange();
    range.selectNodeContents(text);
    const lines = [...range.getClientRects()].filter((line) => line.width);
    // From the text outwards: the first box that it does not fit, unless one scrolls before.
    for (let box = holder; box && box !== root.parentElement; box = box.parentElement) {
      const style = getComputedStyle(box);
      if (style.display === "inline" || style.display === "contents") continue;
      if (box.getBoundingClientRect().width <= 1) break;
      if (/auto|scroll/.test(style.overflowX)) break;
      const edge = box.getBoundingClientRect();
      if (!lines.some((line) => line.right > edge.right + 1.5 || line.left < edge.left - 1.5)) continue;
      if (!excused(box, text.data)) tell(box, text.data, /hidden|clip/.test(style.overflowX) ? "is cut" : "spills out of its box");
      break;
    }
  }
  return [...found];
}

export default async ({ page, screen, settled, shot }) => {
  const size = page.viewportSize();
  const closeAll = () => page.evaluate(async () => {
    document.querySelectorAll("dialog[open]").forEach((d) => { d.close(); d.remove(); });
    document.querySelectorAll(".form[data-dirty]").forEach((f) => delete f.dataset.dirty);
    (await import("/windows.js")).closeAll();
  });
  const fresh = async (name) => {
    await closeAll();
    await page.evaluate((n) => { import("/ui.js").then((m) => m.open(n)); }, name);
    await settled();
    const asked = page.locator("dialog[open] button.main");
    if (await asked.count() && !(await page.locator("#screen").count())) {
      await asked.first().click();
      await settled();
    }
  };
  const faults = new Map();
  /** Looks at what is in front, on the usual screen and on the smallest one. */
  const look = async (name, state) => {
    for (const [width, height] of [[1366, 768], [1024, 700]]) {
      await page.setViewportSize({ width, height });
      await settled();
      for (const line of await page.evaluate(cutTexts)) {
        const all = faults.get(name) ?? new Map();
        all.set(`${state}${line.replace(/ \d+ in \d+$/, "")}`, `${state}${line} at ${width}`);
        faults.set(name, all);
      }
    }
  };
  const names = await page.evaluate(async () => { const m = await import("/ui.js"); return Object.keys(m.screens).filter(m.allowed); });
  assert.ok(names.length > 60, `${names.length} windows`);
  for (const name of names) {
    await fresh(name);
    await look(name, "");
    // The other pages of one of the windows that are kept clean.
    const pages = kept.includes(name) ? screen.locator(".bar.tabs:not(.pages) > button:enabled") : null;
    for (let at = 0; pages && at < await pages.count(); at += 1) {
      const tab = pages.nth(at);
      if (await tab.getAttribute("aria-pressed") === "true") continue;
      const title = await tab.textContent();
      await tab.click();
      await settled();
      await look(name, `[${title}] `);
    }
    await fresh(name);
    const add = screen.getByRole("button", { name: /^Adaug/ }).first();
    if (await add.count() && await add.isEnabled()) {
      await add.click();
      await settled();
      await look(name, "[adding] ");
    }
  }
  await closeAll();
  await page.setViewportSize(size);
  const told = (wanted) => [...faults].filter(([name]) => kept.includes(name) === wanted)
    .map(([name, all]) => `${name} (${all.size})\n  ${[...all.values()].slice(0, wanted ? all.size : 6).join("\n  ")}`);
  if (told(false).length) console.log(`cut texts in other windows:\n${told(false).join("\n")}`);
  await shot("cut");
  if (told(true).length) console.log(`cut texts in the windows that are kept clean:\n${told(true).join("\n")}`);
  assert.deepEqual(told(true).map((t) => t.split(" ")[0]), []);
};
