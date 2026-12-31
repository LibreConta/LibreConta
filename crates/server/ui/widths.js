// The widths of the columns, moved with the mouse and kept for the next time.
import { el } from "./ui.js";
import { rules } from "./windows.js";

const WIDTHS = "libreconta.columns";
const keptWidths = () => { try { return JSON.parse(localStorage.getItem(WIDTHS) ?? "{}"); } catch { return {}; } };
export const forgetWidths = () => localStorage.removeItem(WIDTHS);
/** Keeps the first columns in sight while the table is scrolled sideways. */
export function pin(node, count) {
  node.classList.add("pinned");
  const set = () => {
    let left = 0;
    [...node.querySelectorAll("thead tr:last-child th")].slice(0, count).forEach((th, at) => {
      node.style.setProperty(`--pin${at + 1}`, `${left}px`);
      left += th.offsetWidth;
    });
  };
  new ResizeObserver(set).observe(node.querySelector("table"));
}
/** The edges of the titles move the columns; the widths stay for the next time. */
export function widths(root, node, index) {
  const table = node.querySelector("table");
  const titles = [...table.tHead.rows[table.tHead.rows.length - 1].cells];
  const key = `${root.win?.name}/${index}/${titles.length}`;
  const set = (list) => {
    table.querySelector("colgroup")?.remove();
    table.prepend(el("colgroup", {}, ...list.map(() => el("col"))));
    [...table.querySelectorAll("col")].forEach((col, at) => { col.style.width = `${list[at]}px`; });
    table.style.width = `${list.reduce((a, b) => a + b, 0)}px`;
    table.classList.add("fixed");
  };
  const kept = rules.remember ? keptWidths()[key] : null;
  if (kept) set(kept);
  titles.forEach((title, at) => {
    const edge = el("span", { class: "grip" });
    edge.addEventListener("click", (e) => e.stopPropagation());
    edge.addEventListener("pointerdown", (event) => {
      event.preventDefault();
      event.stopPropagation();
      const list = titles.map((th) => th.offsetWidth);
      const start = { x: event.clientX, width: list[at] };
      edge.setPointerCapture(event.pointerId);
      const move = (e) => { list[at] = Math.max(24, start.width + e.clientX - start.x); set(list); };
      const done = () => {
        edge.removeEventListener("pointermove", move);
        edge.removeEventListener("pointerup", done);
        if (rules.remember) localStorage.setItem(WIDTHS, JSON.stringify({ ...keptWidths(), [key]: list }));
      };
      edge.addEventListener("pointermove", move);
      edge.addEventListener("pointerup", done);
    });
    title.append(edge);
  });
}
