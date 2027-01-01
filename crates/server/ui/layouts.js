// Where each control of the old program stands, screen by screen: the row of tools over the
// first table (`head`), what stands at the right end of it (`right`), the row over the lines of
// a document (`lines`, `linesRight`) and the buttons at the bottom (`foot`). The names are those
// of our buttons; `[label, names]` is one button that opens the list of these. What a screen has
// besides stands under "Mai multe" at the end of the same row.
const table = ["Căutare", "Export date"];
const record = [...table, "Copiere", "Lipire"];
const documents = (own, direction) => ({
  head: [...record, "Atașamente", "Import", ...own, "Filtrare", "Imprimare", "-", ...(direction === "in" ? ["Etichete"] : ["E-mail client"]), "Cont", "e-Transport",
    ...(direction === "in" ? [] : ["Operare rapidă"])],
  right: ["Detalii", "Listă"],
  lines: [...record, "Import linii", "Discount", ...(direction === "in" ? [] : ["Anexă coduri și greutăți"]), "Serii", "-", "Asociere aviz", "Asociere comenzi"],
  linesRight: direction === "in" ? ["Bon de consum", "Facturi asociate (transport)"] : ["Bon fiscal (fișier)"],
  foot: direction === "in" ? ["Validez", "Plată", "Stornez", "N.C.", ["Tipări_re...", ["Tipărire NIR", "Tipărire factură"]], "Devalidez"]
    : ["Validez", "Garanție", "Încasare", "Stornez", "N.C.", "Tipărire factură", "Devalidez"],
});
const partners = (all) => ({ head: [...record, "Atașamente", "Import", "Verificare", all], right: ["Detalii", "Listă"], foot: [] });
const stockReport = (last) => ({ head: [...table, "Grafic", "Deschide operația", "Fișa articolului"], foot: ["Situație", "Detaliat", "Cumulat pe articole", ...last, "Tipărire"], low: true });
const tradeReport = (partners) => ({ ...stockReport([]), foot: ["Situație", "Situație detaliată", "Articole", partners, "Tipărire"] });
const statementOf = (word) => ({
  flat: true, under: true,
  head: ["Solduri zero", ...table, "Grafic", "Fișa contului", "E-mail (ciorne)"],
  right: ["Reglare", "Verificare", "Confirmare sold"],
  foot: ["Tipărire", "Tipărire neachitate", `Facturi + ${word}`, `${word[0].toLocaleUpperCase("ro")}${word.slice(1)} + facturi`],
});
const register = (days, foot) => ({ head: [...table, ...days], lines: [...record, "Atașamente"], foot });

export const layouts = {
  suppliers: partners("Verificare toți furnizorii"),
  customers: partners("Verificare toți clienții"),
  agents: { head: record, foot: [] },
  accounts: { head: record, right: ["Actualizare"], foot: [] },
  warehouses: { head: [...record, "Atașamente"], foot: [] },
  items: { head: [...record, "Atașamente", "Filtrare", "Imprimare", "Etichete", "Tipărire cu cod de bare", "Import din fișier", "Rețetă", "Prețuri", "Loturi", "Cotă TVA"], foot: ["Coduri NC și CPV", "Liste de oferte"] },
  itemTypes: { head: [...record, "Atașamente"], foot: [] },
  groups: { head: [...record, "Atașamente"], foot: [] },
  branches: { head: record, foot: [] },
  employees: {
    head: [...record, "Atașamente", "Imprimare", "Adeverințe", "Import", "Operare rapidă"], right: ["Detalii", "Listă"], foot: ["Simulare calcul salariu", "REGES", "Sporuri permanente", "Situație", "Situație C.O."],
  },
  entries: { head: [...record, "Import", "Atașamente", "Filtrare", "Salt"], right: ["Egalizare"], foot: ["Fișă debit", "Fișă credit", "Tipărire"] },
  purchases: documents([], "in"),
  sales: documents(["Import din magazine online"], "out"),
  purchasesFx: documents([], "in"),
  salesFx: documents([], "out"),
  assets: {
    head: [...record, "Atașamente", "Import"], foot: ["Recepție", "Fișa", "Clase", "Plan amortizare", "Notă de scoatere din evidență", "Proces verbal (casare, reevaluare)", "Tipărire"],
  },
  transfers: {
    head: [...record, "Atașamente", "Filtrare", "e-Transport"], lines: [...record], linesRight: ["Extindere (preț nou)"],
    foot: ["Validez", "Garanție", ["_Transfer...", ["Tipărire", "Tipărire din aceeași dată", "Cumulat pe dată"]], "Notă de recepție", "Aviz de însoțire", "Devalidez"],
  },
  consumption: { head: [...record, "Atașamente", "Filtrare"], lines: [...record], foot: ["Validez", ["Tipări_re...", ["Tipărire", "Tipărire din aceeași dată", "Cumulat pe dată"]], "Devalidez"] },
  production: {
    head: [...record, "Atașamente", "Filtrare", "Import produse"], lines: [...record], linesRight: ["Validez consumurile", "Devalidez consumurile"],
    foot: ["Validez", ["_Bon de predare...", ["Tipărire", "Tipărire din aceeași dată", "Cumulat pe dată", "Cu consumuri", "Consumuri"]], "Devalidez"],
  },
  openingStock: {
    head: [...record, "Serii", "Lot", "Preluare din Excel", "Machetă Excel", "Preluare din altă societate"], foot: ["Validez", "Tipărire", "Devalidez"],
  },
  cash: register(["Monetar", "Import extras"], [["_Registru...", ["Tipărire"]], "Chitanță", "Contract de creditare", "Dispoziție", "Notă de transfer"]),
  bank: register(["Import extras"], [["_Jurnal...", ["Tipărire"]], "Ordin de plată", "Contract de creditare"]),
  advances: register(["Import extras"], [["_Jurnal...", ["Tipărire"]], "Decont de cheltuieli"]),
  cashFx: register(["Import extras"], [["_Registru...", ["Tipărire"]], "Chitanță", "Contract de creditare", "Dispoziție", "Notă de transfer"]),
  bankFx: register(["Import extras"], [["_Jurnal...", ["Tipărire"]], "Ordin de plată", "Contract de creditare"]),
  advancesFx: register(["Import extras"], [["_Jurnal...", ["Tipărire"]], "Decont de cheltuieli"]),
  cheques: { under: true, head: table, foot: ["Decontare", "Detalii decontare"] },
  payroll: {
    head: [...table, "Filtrare", "Atașamente"], right: ["Card", "Pontaj"], lines: [...table, "Actualizare date"], linesRight: ["Tichete", "Rețineri", "Concedii", "Detalii"],
    foot: ["Validez", "N.C.", "Plată", ["Tipări_re...", ["Stat de plată", "Listă de avansuri", "Fluturași", "Recapitulație", "Situație sporuri", "Centralizator sporuri", "Situație rețineri", "Centralizator rețineri",
      "Lista CM", "Centralizator CM", "Centralizator integral", "Fluturași pe e-mail"]], "Devalidez", "Declarația unică 112"],
  },
  leaves: { head: [...record, "Atașamente"], foot: ["Calcul bază", "Lista CM", "Centralizator CM", "Centralizator integral"] },
  otherLeaves: { head: [...record, "Atașamente"], foot: ["Programare concedii odihnă", "Cerere / decizie"] },
  // The timesheet stands in the window of the payroll.
  timesheet: { head: table, right: ["Actualizare date"], foot: ["Tipărire", "Tipărire pe puncte de lucru", "Înapoi"] },
  supplierStatement: statementOf("plăți"),
  customerStatement: statementOf("încasări"),
  journal: { flat: true, low: true, head: [...table, "Salt", "Fișă debit", "Fișă credit"], foot: ["Tipărire cumulată pe sintetice", "Tipărire cumulată pe sintetice și date", "Tipărire"] },
  balance: { low: true, head: [...table, "Cont"], foot: ["Tipărire", "Opțiuni"] },
  ledger: { flat: true, low: true, head: [], foot: ["Tipărire", "Tipărire pentru toate conturile"] },
  vat: {
    flat: true, under: true, head: table, right: ["TVA deductibilă", "TVA colectată"], foot: ["Actualizare date", "Generare XML", "Generare PDF", "Tipărire OP", "Tipărire"],
  },
  management: { flat: true, under: true, head: [...table, "Vizualizare document"], foot: ["Tipărire", "Tipărire pe zile"] },
  sgr: { under: true, head: ["Solduri zero", ...table], foot: ["Situație", "Situație detaliată", "Tipărire pe zile", "Cumulat pe zile", "Ambalaje și asocieri"] },
  chequeReport: { flat: true, low: true, head: table, foot: ["Tipărire"] },
  stockStatus: {
    under: true, head: ["Solduri zero", "Export date", "Căutare", "Grafic", "Fișa articolului"],
    foot: [["Tipări_re...", ["Tipărire", "Numai sume finale", "Numai totaluri", "Totaluri pe tip", "Totaluri pe cont", "Grupat după tip", "Grupat după cont"]]],
  },
  inventory: { head: ["Solduri zero", "Export date", "Căutare"], foot: ["Tipărire"] },
  sheet: { low: true, head: [...table, "Grafic", "Salt"], foot: ["Tipărire", "Tipărire toate"] },
  itemCard: { under: true, head: [...table, "Deschide operația"], foot: ["Descărcări", "Tipărire", "Tipărire toate fișele"] },
  purchasesReport: tradeReport("Furnizori"),
  salesReport: tradeReport("Clienți"),
  consumptionReport: stockReport([]),
  objectsReport: stockReport([]),
  productionReport: { under: true, head: ["Fișa articolului", "Grafic", "Export date", "Căutare"], foot: ["Tipărire", "Predări cu consumuri", "Cumulat cu consumuri"] },
  orders: {
    head: [...record, "Atașamente", "Filtrare"], lines: [...record],
    foot: [["_Comanda...", ["Tipărire comandă", "Ofertă / proformă", "Cu consumuri", "Doar consumuri", "Deviz", "Situație", "Situație detaliată", "Situație pe articole", "Situație pe parteneri", "Fișier XML"]], "Generare factură"],
  },
  orderStatus: { low: true, head: [...table, "Grafic"], foot: ["Situație", "Situație detaliată", "Articole", "Terți", "Consumuri"] },
  contracts: { head: record },
  deferrals: { head: [...record, "Filtrare"], foot: ["Tipărire"] },
  workNorms: { head: record, foot: ["Pe salariați", "Pe norme", "Lista norme"] },
  perDiem: { head: [...record, "Atașamente", "Ordin de deplasare"], foot: ["Plata", "Situația diurnelor"] },
  filings: { head: ["Actualizare", "Validez și semnez", "Depun la ANAF", "Recipisa", "-", "Căutare", "Export date"], right: ["Alege certificatul", "Setări"], foot: [] },
  filingsSpv: { head: ["Actualizez mesajele"], right: ["Alege certificatul", "Setări"], foot: [] },
  saft: { under: true, head: table, foot: ["Coduri taxe și impozite", "Anulare coduri puse manual"] },
  d205: { under: true, head: record, foot: ["Generare PDF", "Generare XML"] },
  shareholders: { head: [...record, "Atașamente"], foot: ["Declarație beneficiari reali - online", "Declarație beneficiari reali - ghișeu"] },
  vehicles: { head: [...record, "Atașamente"] },
  firms: { head: record, foot: ["Lucrez cu societatea selectată", "Preluare date contabile", "Preluare stocuri inițiale"] },
  users: { head: record, right: ["Jurnal operații"] },
  numbering: { head: ["Decizia de numerotare", ...record], foot: [] },
};

/** What the hint of a tool says, and the letter that works together with Alt. */
export const hints = {
  "Căutare": ["Căutare șir de caractere în listă", "f"],
  "Export date": ["Export în Excel, CSV, TXT, XML", "x"],
  "Copiere": ["Copiere (cu Alt sau Shift: documentul întreg, cu linii)"],
  "Lipire": ["Lipire"],
  "Atașamente": ["Link către fișier"],
  "Filtrare": ["Filtrare", "q"],
  "Imprimare": ["Tipărire"],
  "Import": ["Import din fișiere"],
  "Cont": ["Vizualizare fișa contului", "w"],
  "Nr. crt.": ["Numerotează liniile"],
  "Import din magazine online": ["Import facturi din platforme de eCommerce"],
  "E-mail client": ["Trimite pe mail factura curentă"],
  "e-Transport": ["Generare e-Transport"],
  "Operare rapidă": ["Operare rapidă (cu coduri de bare)"],
  "Import linii": ["Import articole și cantități din fișiere"],
  "Import produse": ["Import produse și cantități din fișiere: câte un bon de producție pentru fiecare rând"],
  "Discount": ["Calcul discount", "u"],
  "Anexă coduri și greutăți": ["Tipărire anexă cu coduri de bare grafice și greutate"],
  "Etichete": ["Tipărire etichete"],
  "Salt": ["Vizualizare document aferent poziției selectate", "w"],
  "Actualizare": ["Actualizarea planului de conturi"],
  "Deschide operația": ["Vizualizare document aferent poziției selectate", "w"],
  "Verificare": ["Verificare la ANAF a partenerului selectat. Se trimite numai codul fiscal"],
  "Prețuri": ["Prețuri și coduri: prețul cu TVA, codurile de bare, tipul SAF-T"],
  "Cotă TVA": ["Schimbare cotă TVA la mai multe articole"],
  "Recepție": ["Tipărire proces verbal de recepție"],
  "Fișa": ["Tipărire fișa mijlocului fix"],
  "Clase": ["Clasele de imobilizări"],
  "Fișă debit": ["Vizualizare fișa contului debitor"],
  "Fișă credit": ["Vizualizare fișa contului creditor"],
  "Fișa contului": ["Vizualizare fișa contului", "w"],
  "Fișa articolului": ["Vizualizare fișa articolului"],
  "Solduri zero": ["Ascunde sau arată pozițiile cu sold zero"],
  "Grafic": ["Reprezentare grafică"],
  "Monetar": ["Monetar"],
  "Import extras": ["Import extras de cont din fișiere"],
  "E-mail (ciorne)": ["Trimitere pe mail a situației"],
};
