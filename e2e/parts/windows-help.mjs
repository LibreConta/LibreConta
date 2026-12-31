// The manual has a chapter for salaries, stocks, fixed assets and reports, and F1 opens the one of
// the screen in front.
export default async ({ page, screen, go, title }) => {
  const chapter = (name) => screen.getByRole("button", { name, exact: true });
  const read = (heading) => screen.locator("article.help h2", { hasText: heading }).waitFor();
  await go("Ajutor", "Manual de utilizare");
  await title("Manual de utilizare");
  for (const name of ["Salarii și concedii", "Stocuri și producție", "Imobilizări", "Situații"]) {
    await chapter(name).click();
    await read(name);
  }
  for (const name of ["Preluare societăți din SAGA C", "Solduri și stocuri de început", "Import din fișiere XML, DBF, CSV"]) await chapter(name).waitFor();
  await go("Operații", "State salarii");
  await title("State salarii");
  await page.keyboard.press("F1");
  await title("Manual de utilizare");
  await read("Salarii și concedii");
};
