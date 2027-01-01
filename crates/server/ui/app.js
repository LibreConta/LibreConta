// The entry point: it gathers the screens and handles the keyboard.
import { assetScreens } from "./assets.js";
import { automationScreens } from "./automation.js";
import { account, signIn } from "./auth.js";
import { books } from "./books.js";
import "./common.js";
import { companyScreens, extendSettings } from "./company.js";
import { helpScreens } from "./help.js";
import { importScreens } from "./importing.js";
import { accountReports } from "./ledgers.js";
import { maintenanceScreens } from "./maintenance.js";
import { extendOffice, officeScreens } from "./office.js";
import { commerce } from "./commerce.js";
import { currency } from "./currency.js";
import { efacturaScreens } from "./efactura.js";
import { etransportScreens } from "./etransport.js";
import { filingsScreens } from "./filings.js";
import { logisticsScreens } from "./logistics.js";
import { trade } from "./documents.js";
import { fleetScreens } from "./fleet.js";
import { holderScreens } from "./holders.js";
import { saftScreens } from "./saft.js";
import { statementScreens } from "./statements.js";
import { master } from "./master.js";
import { leaveScreens } from "./leaves.js";
import { payrollScreens } from "./payroll.js";
import { retail } from "./retail.js";
import { peopleScreens } from "./people.js";
import { stock } from "./stock.js";
import { treasury } from "./treasury.js";
import "./records.js";
import { actions, allowed, call, closeMenus, drawMenu, guarded, leaveScreen, open, screens, shortcuts } from "./ui.js";
import { reports } from "./vat.js";
import { sagaScreens, offerSaga } from "./saga.js";
import { startWith } from "./start.js";
import { fieldsOf } from "./combo.js";
import "./frame.js";
import { tell } from "./shell.js";

Object.assign(screens, books, accountReports, master, trade, treasury, reports, stock, payrollScreens, leaveScreens, assetScreens, account, helpScreens, companyScreens, maintenanceScreens, importScreens, officeScreens);
Object.assign(screens, statementScreens, saftScreens, holderScreens, fleetScreens, commerce, currency, retail, efacturaScreens, etransportScreens, logisticsScreens, peopleScreens, sagaScreens, automationScreens, filingsScreens);
extendSettings();
extendOffice();

document.addEventListener("keydown", (event) => {
  // A question or a login in front keeps the keys from the screen behind it.
  if (document.querySelector("dialog[open]")) {
    if (shortcuts.has(event.key)) event.preventDefault();
    return;
  }
  const plain = !(event.altKey || event.ctrlKey || event.metaKey || event.shiftKey);
  const screen = plain && shortcuts.get(event.key);
  // The keys of the program are not those of the browser, also when they lead nowhere now.
  if (screen || event.altKey && !event.ctrlKey && /^\p{L}$/u.test(event.key)) event.preventDefault();
  if (screen && allowed(screen)) {
    guarded(() => (actions[screen] ? actions[screen]() : open(screen)))();
  }
  if (event.altKey && !event.ctrlKey && event.key.length === 1) {
    const key = CSS.escape(event.key.toLowerCase());
    // An open form comes first, so Alt+R cancels it and prints nothing; then the last match.
    const matches = [...document.querySelectorAll(`#screen button:is([data-key="${key}"], [data-also="${key}"]):enabled`)].filter((node) => !node.hidden);
    const target = matches.findLast((node) => node.closest(".form")) ?? matches.at(-1);
    const title = document.querySelector(`#menu > details[data-key="${key}"] > summary`);
    if (target) { event.preventDefault(); target.click(); }
    else if (title) { event.preventDefault(); title.click(); title.parentElement.querySelector("button:enabled")?.focus(); }
  }
  if (event.key === "Enter" && !event.ctrlKey && event.target.matches("#screen .form input, #screen .form select")) {
    const fields = fieldsOf(event.target.closest(".form"));
    const next = fields[fields.indexOf(event.target) + 1] ?? (event.target.closest(".inline") ? fields.at(-1) : null);
    if (next && next !== event.target) { event.preventDefault(); next.focus(); next.select?.(); }
  }
  if (event.key === "Escape" && plain) {
    // Escape closes what was opened last: a menu, then the window in front.
    if (document.querySelector("nav details[open]")) return closeMenus();
    if (document.querySelector("#screen")) { event.preventDefault(); guarded(leaveScreen)(); }
  }
  // In an open menu a letter chooses the entry where it is underlined; when it stands under
  // more of them, it goes from one to the next.
  if (event.target.closest?.("#menu") && !event.altKey && !event.ctrlKey && event.key.length === 1) {
    const opened = event.target.closest("#menu details.sub[open]") ?? event.target.closest("#menu > details[open]");
    const found = [...(opened?.querySelectorAll(`:scope > div > [data-letter="${CSS.escape(event.key.toLowerCase())}"]`) ?? [])].filter((node) => !node.disabled);
    if (found.length) event.preventDefault();
    const next = found[(found.indexOf(document.activeElement) + 1) % found.length];
    if (found.length === 1 && next.matches("button")) return next.click();
    if (next?.matches("details")) { next.open = true; next.querySelector("button:enabled")?.focus(); } else next?.focus();
    if (found.length) return;
  }
  if (event.target.closest?.("#menu") && ["ArrowDown", "ArrowUp", "ArrowLeft", "ArrowRight"].includes(event.key)) walkMenu(event);
});

document.addEventListener("whole", (event) => {
  const form = event.target.closest("#screen .form.inline");
  if (!form) return;
  const fields = fieldsOf(form);
  const next = fields[fields.indexOf(event.target) + 1];
  next?.focus();
  next?.select?.();
});

/** The arrows go through an open menu, and from one menu to the next. */
function walkMenu(event) {
  const opened = event.target.closest("#menu > details");
  if (!opened) return;
  event.preventDefault();
  if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
    const all = [...document.querySelectorAll("#menu > details")];
    const next = all[(all.indexOf(opened) + (event.key === "ArrowRight" ? 1 : all.length - 1)) % all.length];
    next.open = true;
    next.querySelector("button:enabled, .sub > summary")?.focus();
    return;
  }
  opened.open = true;
  const entries = [...opened.querySelectorAll(":scope > div button:enabled, :scope > div summary")].filter((node) => node.offsetParent !== null);
  const at = entries.indexOf(document.activeElement);
  entries[(at + (event.key === "ArrowDown" ? 1 : entries.length - 1)) % entries.length]?.focus();
}
// With one menu open, the mouse opens the others by passing over them.
document.addEventListener("pointerover", (event) => {
  const over = event.target.closest?.("#menu > details");
  const opened = document.querySelector("#menu > details[open]");
  if (over && opened && over !== opened) { opened.open = false; over.open = true; }
});

document.addEventListener("click", (event) => {
  for (const node of document.querySelectorAll("nav details[open]")) if (!node.contains(event.target)) node.open = false;
});

guarded(async () => {
  await signIn();
  tell("ready");
  drawMenu();
  const firms = await call("GET", "");
  if (firms.length) return startWith(firms);
  await open("firms");
  await offerSaga();
})();
