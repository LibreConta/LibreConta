// Light or dark, set before the first drawing: what was chosen here, or what the system uses.
// Not a module, because modules run after the page has shown.
(() => {
  // What this browser kept while the program was called TheOSAGA.
  for (const key of Object.keys(localStorage)) {
    if (!/^theosaga[.-]/.test(key)) continue;
    const own = key.replace("theosaga", "libreconta");
    if (localStorage.getItem(own) === null) localStorage.setItem(own, localStorage.getItem(key));
    localStorage.removeItem(key);
  }
  // The window of the program keeps the last one too, whatever address the page has.
  const chosen = window.keptTheme ?? localStorage.getItem("libreconta.theme");
  const dark = chosen ? chosen === "dark" : matchMedia("(prefers-color-scheme: dark)").matches;
  document.documentElement.dataset.theme = dark ? "dark" : "light";
})();
