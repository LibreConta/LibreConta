// A list that is typed in: letters keep the entries that contain them, the arrows go through
// them, Enter or Tab takes the marked one. The list itself stays underneath and keeps the value.
import { el } from "./ui.js";

const plain = (text) => text.toLocaleLowerCase("ro").normalize("NFD").replace(/[\u0300-\u036f]/g, "");
const MANY = 200;

/** Short lists stay as they are: a letter already finds their entries. With `free`, the field
 * of a name, a text that is not in the list becomes that name. */
export function combine(select, free = null) {
  if (select.dataset.combo || select.options.length < 8 && !["partner", "item"].includes(select.name)) return;
  select.dataset.combo = "1";
  select.tabIndex = -1;
  // Read aloud, the box has the words of its field, not the name that the program gives it.
  const words = [...(select.closest("label")?.childNodes ?? [])].filter((n) => n.nodeType === Node.TEXT_NODE).map((n) => n.textContent).join(" ").trim() || select.title || select.name;
  const input = el("input", { type: "text", class: "combo", role: "combobox", autocomplete: "off", "aria-expanded": "false", "aria-label": words, "data-for": select.name, placeholder: select.dataset.example ?? (select.name === "item" ? "cod sau denumire" : null), disabled: select.disabled });
  const list = el("ul", { class: "combo-list", role: "listbox", "aria-label": words, popover: "manual" });
  const chosen = () => select.selectedOptions[0]?.text ?? "";
  // The code has a column of its own; the name is what the row shows.
  const short = (text) => (["partner", "item"].includes(select.name) ? text.replace(/^\S+\s+/, "") : text);
  const named = () => free && !select.value;
  const draw = () => { missed = false; input.value = named() ? free.value : short(chosen()); input.title = named() ? "" : chosen() || (select.dataset.help ?? ""); input.disabled = select.disabled; };
  const name = (text) => {
    if (!free || free.readOnly || text === (named() ? free.value : short(chosen()))) return;
    if (select.value) {
      select.value = "";
      select.dispatchEvent(new Event("change", { bubbles: true }));
    }
    free.value = text;
    for (const kind of ["input", "change"]) free.dispatchEvent(new Event(kind, { bubbles: true }));
  };
  let shown = [];
  let at = -1;
  // What is typed now stands in no entry.
  let missed = false;
  const mark = (index) => {
    at = index;
    [...list.children].forEach((node, n) => node.setAttribute("aria-selected", String(n === at)));
    list.children[at]?.scrollIntoView({ block: "nearest" });
  };
  const close = () => {
    if (list.isConnected) { list.hidePopover?.(); list.remove(); }
    input.setAttribute("aria-expanded", "false");
    shown = [];
    at = -1;
  };
  const openList = (all) => {
    const wanted = all ? "" : plain(input.value.trim());
    shown = [...select.options].filter((o) => !o.disabled && o.text && (!wanted || plain(o.text).includes(wanted)));
    // What starts with the letters comes before what only contains them.
    if (wanted) shown.sort((a, b) => Number(!plain(short(a.text)).startsWith(wanted)) - Number(!plain(short(b.text)).startsWith(wanted)));
    const more = shown.length - MANY;
    shown = shown.slice(0, MANY);
    missed = Boolean(wanted) && !shown.length;
    list.replaceChildren(...shown.map((o, n) => el("li", { role: "option", onpointerdown: (e) => { e.preventDefault(); take(n); } }, o.text)),
      ...(free && wanted ? [el("li", { class: "note", onpointerdown: (e) => { e.preventDefault(); const text = input.value.trim(); close(); name(text); draw(); } }, `„${input.value.trim()}”, fără articol`)] : []),
      ...(more > 0 ? [el("li", { class: "note" }, `încă ${more}; scrieți mai mult`)] : []));
    if (!shown.length) return close();
    if (!list.isConnected) {
      (input.closest("dialog") ?? document.body).append(list);
      list.showPopover?.();
    }
    const box = input.getBoundingClientRect();
    list.style.left = `${box.left}px`;
    list.style.minWidth = `${Math.max(box.width, 220)}px`;
    const below = innerHeight - box.bottom;
    const height = Math.min(list.scrollHeight, 260);
    list.style.top = below > height || below > box.top ? `${box.bottom}px` : `${box.top - height}px`;
    list.style.maxHeight = `${Math.min(260, Math.max(below, box.top) - 8)}px`;
    input.setAttribute("aria-expanded", "true");
    const current = shown.indexOf(select.selectedOptions[0]);
    mark(all && current >= 0 ? current : 0);
  };
  const take = (index) => {
    const option = shown[index];
    close();
    if (option && option.value !== select.value) {
      select.value = option.value;
      select.dispatchEvent(new Event("input", { bubbles: true }));
      select.dispatchEvent(new Event("change", { bubbles: true }));
    }
    draw();
  };
  input.addEventListener("input", () => openList(false));
  input.addEventListener("pointerdown", () => { if (document.activeElement === input && !shown.length) openList(true); });
  input.addEventListener("focus", () => input.select());
  input.addEventListener("keydown", (event) => {
    const { key } = event;
    if (key === "ArrowDown" || key === "ArrowUp" || key === "F4") {
      event.preventDefault();
      event.stopPropagation();
      if (!shown.length) openList(true);
      else mark(Math.min(shown.length - 1, Math.max(0, at + (key === "ArrowUp" ? -1 : 1))));
    } else if (key === "Escape" && shown.length) {
      event.preventDefault();
      event.stopPropagation();
      close();
      draw();
    } else if ((key === "Enter" || key === "Tab") && shown.length) take(at);
    else if (key === "Enter" && select.unknown && missed && (!free || free.readOnly)) {
      // As the reference program, a name that nothing contains is asked about: shall it be added?
      event.preventDefault();
      event.stopPropagation();
      select.unknown(input.value.trim());
    }
  });
  input.addEventListener("blur", () => {
    const text = input.value.trim();
    // Letters that found nothing are a name; those with a list open were only a search.
    if (free && text && !shown.length) name(text);
    close();
    draw();
  });
  select.addEventListener("change", draw);
  // The screens fill some lists again while the form is open.
  new MutationObserver(draw).observe(select, { childList: true, attributes: true, attributeFilter: ["disabled"] });
  // A value that is set by the program raises no event.
  const own = Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, "value");
  Object.defineProperty(select, "value", { configurable: true, get() { return own.get.call(this); }, set(v) { own.set.call(this, v); draw(); } });
  select.classList.add("under");
  select.before(input);
  draw();
  if (document.activeElement === select) input.focus();
}

const reachable = (node) => node.tabIndex >= 0 && node.offsetParent !== null && !node.readOnly;
/** The fields of a form in the order in which Enter goes through them. */
export function fieldsOf(form) {
  const all = [...form.querySelectorAll("input:enabled, select:enabled, button:enabled")].filter(reachable);
  if (!form.classList.contains("inline")) return all;
  // A button beside a field is reached with Tab; Enter goes past it and does not press it.
  const cells = all.filter((node) => node.closest(".cell") && !node.matches("button"));
  const save = form.closest(".screen")?.querySelector(".standin");
  return save ? [...cells, save] : cells;
}
