// The small pictures of the menu and of the buttons. They are drawn here, on a square of 16
// units. A part that starts with "*" is filled, the others are lines.
const box = "M2.5 2.5h11v11h-11z";
const page = "M3.5 1.5h6l3 3v10h-9z M9.5 1.5v3h3";
const person = "*M8 2a2.6 2.6 0 1 0 0 5.2A2.6 2.6 0 0 0 8 2z M3 14c0-3.4 2-5.4 5-5.4s5 2 5 5.4z";
const coin = "*M12.2 8.6a3.2 3.2 0 1 0 0 6.4 3.2 3.2 0 0 0 0-6.4z";
const bank = "*M8 1.5 1.8 5v1.3h12.4V5z M3 7.2h1.8v5H3z M7.1 7.2h1.8v5H7.1z M11.2 7.2H13v5h-1.8z M1.8 13h12.4v1.5H1.8z";
const till = "*M4.5 2h7v3h-7z M3 6h10l1.5 5h-13z M1.5 12h13v2.5h-13z";
const report = `${page} M5.5 8h5 M5.5 10.5h5`;

const drawings = {
  // The tool row.
  search: "M6.8 2.2a4.4 4.4 0 1 0 0 8.8 4.4 4.4 0 0 0 0-8.8z|M10.2 10.2 14 14",
  filter: "*M2 2.5h12L9.5 8v5.5l-3-1.6V8z",
  copy: "M5.5 4.5h8v10h-8z|M10.5 4.5v-3h-8v10h3|M7.5 8h4 M7.5 10.5h4",
  paste: "M3.5 3.5h9v11h-9z|*M6 1.8h4v3H6z|M5.8 8h4.4 M5.8 10.5h4.4",
  export: "M2.5 9.5v4h11v-4|M8 10.5V2.6|*M8 1.2 4.6 5.4h6.8z",
  import: "M2.5 9.5v4h11v-4|M8 1.6v8|*M8 11.4 4.6 7.2h6.8z",
  print: "M4.5 6V1.8h7V6|*M2 6h12v5.5h-2V9.8H4v1.7H2z|M4.5 10.5h7v4h-7z",
  numbered: "M6.5 3.5h8 M6.5 8h8 M6.5 12.5h8|*M2 2.5h2v2H2z M2 7h2v2H2z M2 11.5h2v2H2z",
  zero: "M8 3.2c-2.4 0-3.4 2-3.4 4.8s1 4.8 3.4 4.8 3.4-2 3.4-4.8S10.400 3.2 8 3.2z|M2.5 13.5l11-11",
  sheet: `${page}|M5.5 7.500h5 M8 7.500v4.500 M5.500 12h5`,
  attach: "M6.500 9.500l3.500-3.500|M7.200 4.800l1.600-1.600a2.700 2.700 0 0 1 3.900 3.900l-1.800 1.800|M8.800 11.200l-1.600 1.600a2.700 2.700 0 0 1-3.900-3.900l1.800-1.800",
  jump: "M2 4.500h5.500a3 3 0 0 1 0 6H4|*M6 7.700v5.600L1.800 10.500z|M10.500 4.500H14",
  chart: "M2.500 1.500v12h12|*M4.500 8h2v4h-2z M7.500 5h2v7h-2z M10.500 3h2v9h-2z",
  xml: `${page}|M7 7.500 5.200 9.500 7 11.500 M9 7.500l1.800 2L9 11.500`,
  download: "M8 1.500v8.500|*M8 13.500 4 8.500h8z",
  forward: "M1.500 2.500h13v11h-13z|*M4 4.800 7.800 8 4 11.200z M8.200 4.800 12 8l-3.800 3.200z",
  discount: "M3 9.500c0-5 6-6.500 9-3.500|*M13.500 2.500v5h-5z|M9.500 10l4 4 M13.500 10l-4 4",
  coins: "M9.500 3c2.800 0 5 .8 5 1.800s-2.200 1.800-5 1.800-5-.8-5-1.800S6.700 3 9.500 3z|M4.500 4.800v3c0 1 2.200 1.800 5 1.800s5-.8 5-1.800v-3|*M1.500 10.500h7v3h-7z",
  renew: "M13 9.500a5.200 5.200 0 1 1-.4-4.200|*M14.500 1.800v5h-5z",
  draft: "M4 2h6l3 3v9H4z|M6 7h5 M6 9.500h5 M6 12h3",
  // The buttons at the bottom.
  lock: "*M3.500 7h9v7.500h-9z|M5.300 7V4.700a2.700 2.700 0 0 1 5.400 0V7",
  unlock: "*M3.500 7h9v7.500h-9z|M5.300 7V4.200a2.700 2.700 0 0 1 5.200-1",
  exit: "*M8 1a7 7 0 1 0 0 14A7 7 0 0 0 8 1z|M8 4v4.500|M5.600 5.600a3.600 3.600 0 1 0 4.800 0",
  mail: "M1.500 3.500h13v9h-13z|M1.500 3.800 8 9l6.500-5.200",
  calendar: "M2.500 3.500h11v10h-11z|M2.500 6.500h11|M5.500 1.500v3 M10.500 1.500v3|*M4.500 8.500h2v2h-2z M9 8.500h2v2H9z",
  // The switch of the theme.
  moon: "M13.500 9.800A6 6 0 1 1 6.200 2.500a4.800 4.800 0 0 0 7.300 7.300z",
  sun: "M8 4.900a3.100 3.100 0 1 0 0 6.200 3.100 3.100 0 0 0 0-6.200z|M8 1.200v1.500 M8 13.300v1.500 M1.200 8h1.500 M13.300 8h1.500 M3.200 3.200l1.100 1.100 M11.700 11.700l1.100 1.100 M12.800 3.200l-1.100 1.100 M4.300 11.700l-1.100 1.100",
  // The menu.
  suppliers: "M1.500 1.500h8v8h-8z|M1.500 1.500l8 8 M9.500 1.500l-8 8|M8 13.500h5.500V8|*M13.500 6.300 11 9.300h5z",
  customers: "M1.500 1.500h8v8h-8z|M1.500 1.500l8 8 M9.500 1.500l-8 8|M13.500 6.500V12H9|*M6.300 12l3-2.500v5z",
  agents: `*M6 1.800a2 2 0 1 0 0 4 2 2 0 0 0 0-4z M2 11c0-2.600 1.600-4.200 4-4.200s4 1.600 4 4.200z|M9.500 13h5 M12 10.500v5`,
  accounts: "M6.500 3h8 M6.500 6.300h8 M6.500 9.700h8 M6.500 13h8|*M2 2h2.500v2H2z M2 5.300h2.500v2H2z M2 8.700h2.500v2H2z M2 12h2.500v2H2z",
  warehouses: "M1.500 1.500h6v5h-6z|M8.500 9.500h6v5h-6z|M4.500 6.500v5.500h4|M10 4h3v5.500",
  items: `${box}|M2.500 2.500l11 11 M13.500 2.500l-11 11|M8 2.500v11 M2.500 8h11`,
  itemTypes: "M1.500 1.500h5.500v5.500h-5.500z|M9 1.500h5.500v5.500H9z|M1.500 9h5.500v5.500h-5.500z|M9 9h5.500v5.500H9z",
  groups: "M1.500 1.500h5v4h-5z|M9.500 6h5v3.500h-5z|M9.500 11h5v3.500h-5z|M4 5.500v7.300h5.500 M4 7.800h5.500",
  branches: "M8 2v4 M3 10V6h10v4|M1.500 10h3v3.500h-3z M6.500 10h3v3.500h-3z M11.500 10h3v3.500h-3z|M8 6v4",
  employees: person,
  entries: "M12.500 2.500l-9 11|M4.500 2.200a1.900 1.900 0 1 0 0 3.800 1.900 1.900 0 0 0 0-3.800z|M11.500 10a1.900 1.900 0 1 0 0 3.800 1.900 1.900 0 0 0 0-3.800z",
  purchases: "M8 1.500a6.500 6.500 0 1 0 0 13 6.500 6.500 0 0 0 0-13z|M5 11l5-5|*M11.300 4.700H6.500l4.800 4.800z",
  sales: "M8 1.500a6.500 6.500 0 1 0 0 13 6.500 6.500 0 0 0 0-13z|M11 5l-5 5|*M4.700 11.300h4.800L4.700 6.500z",
  purchasesFx: `M6.500 1.500a5 5 0 1 0 0 10 5 5 0 0 0 0-10z|M4.500 8.500l3-3|*M9 4H5.400L9 7.600z|${coin}`,
  salesFx: `M6.500 1.500a5 5 0 1 0 0 10 5 5 0 0 0 0-10z|M8.500 4.500l-3 3|*M4 9h3.600L4 5.400z|${coin}`,
  assets: "M1.500 3.500h8v7.500h-8z|M9.500 6h3l2 2.500V11h-5z|*M4.300 10.500a1.700 1.700 0 1 0 0 3.400 1.700 1.700 0 0 0 0-3.400z M11.700 10.500a1.700 1.700 0 1 0 0 3.400 1.700 1.700 0 0 0 0-3.400z",
  transfers: "M2 5h9|*M10 2l4.500 3L10 8z|M14 11H5|*M6 8l-4.500 3L6 14z",
  consumption: "M8 1.500V7|*M4.500 5.500h7L8 10z|M2.500 9.500v4h11v-4",
  production: "M4 1.500v3.500|*M2 4.500h4L4 7z|M1.500 9h4v5h-4z M6.500 9h4v5h-4z M11.500 9h3v5h-3z|M9 3.500h5.500V7",
  stocktaking: `${box}|M4.500 6l1 1 2-2 M4.500 10.500l1 1 2-2|M9 6h3 M9 10.500h3`,
  objectUse: "M10.500 2a3.500 3.500 0 0 0-3.300 4.600L2 11.800 4.200 14l5.200-5.200A3.500 3.500 0 0 0 14 5.500l-2.300 1L9.500 4.300z",
  disassembly: "M1.500 1.500h5v5h-5z|M9.500 1.500h5v5h-5z|M1.500 9.500h5v5h-5z|M9.500 12h5 M12 9.500v5",
  specialOperations: "M8 1.500v13 M1.500 8h13|M3.400 3.400l9.200 9.200 M12.600 3.400l-9.200 9.200",
  adjustments: "M4 1.500v13 M8 1.500v13 M12 1.500v13|*M2.500 4h3v2.500h-3z M6.500 9h3v2.500h-3z M10.500 6h3v2.500h-3z",
  priceChanges: "M1.500 8.500 8 2h5.500v5.500L7 14z|*M10.800 3.800a1.100 1.100 0 1 0 0 2.200 1.100 1.100 0 0 0 0-2.200z",
  cash: till,
  advances: "*M1.500 9 8 2.500 14.500 9H11v5H5V9z|M7 11.500h2",
  bank,
  cheques: "*M1.500 3.500h13v9h-13z",
  cashFx: `${till}|${coin}`,
  advancesFx: `*M1.500 9 7 3l5.500 6H9.500v4h-5V9z|${coin}`,
  bankFx: `${bank}|${coin}`,
  payroll: "M1.500 3h13v10h-13z|*M5 5a1.600 1.600 0 1 0 0 3.200A1.600 1.600 0 0 0 5 5z M2.700 11.300c0-1.600.9-2.500 2.300-2.500s2.300.9 2.300 2.500z|M9.500 6h3.500 M9.500 8.500h3.500 M9.500 11h2",
  incomes: `${page}|M5.500 7h5 M5.500 9.500h5|*M9 11h4v3H9z`,
  reges: "M2.500 1.500h9v13h-9z|M5 5h4 M5 8h4|*M11 9.500l3.500 1.200v2c0 1.300-1.500 2-3.500 2.800z",
  efactura: `${page}|M5.300 9.200h5.200c0-3.500-5.200-3.500-5.200 0s3.500 3.300 4.900 1.600`,
  closing: "*M3 7h10v7.500H3z|M5 7V4.700a3 3 0 0 1 6 0V7",
  sheetReport: "M3 1.500h7l3 3v10H3z|M5.500 6h5 M5.500 8.500h5 M5.500 11h3",
  balance: "M8 1.500v12.500 M4 14h8 M2.500 4h11|M2.500 4 .800 9h3.400z M13.500 4l-1.700 5h3.400z",
  ledger: `${box}|M2.500 5.500h11|M4.500 8h7 M4.500 10.500h7`,
  vat: "M5.500 1.500h8v13h-8z|M7.500 5h4 M7.500 8h4 M7.500 11h4|*M1.500 3h3v2h-3z M1.500 7h3v2h-3z M1.500 11h3v2h-3z",
  supplierStatement: "M1.500 7v7.500h13V7|M8 12V4|*M8 1.500 4.500 6h7z",
  customerStatement: "M1.500 7v7.500h13V7|M8 2v7|*M8 12 4.500 7.500h7z",
  chequeReport: "*M1.500 2h13v4.500h-13z M1.500 8h13v2.500h-13z M1.500 12h13v2h-13z",
  journal: "M2.500 1.500h11v13h-11z|M2.500 6h11 M2.500 10.300h11|M7 3.800h2 M7 8.200h2 M7 12.400h2",
  inventory: report,
  statements: "M1.500 14.500h13|*M2.500 9h2.500v4.500H2.500z M6.700 6h2.500v7.500H6.700z M11 3h2.500v10.500H11z|M2 6l4.500-3 3 1 4-3",
  saft: "M2 4c0-3.300 9-3.300 9 0v7c0 3.300-9 3.300-9 0z|M2 4c0 3 9 3 9 0 M2 7.500c0 3 9 3 9 0|*M10 9l4.500 3-4.500 3z",
  itemCard: "M1.500 4.500h9v9h-9z|M1.500 4.500l9 9 M10.500 4.500l-9 9|M4.500 1.500h9.500V11",
  purchasesReport: `${page}|*M1 8h4V5.500L8.500 9 5 12.500V10H1z`,
  salesReport: `${page}|*M7 8h4V5.500L14.500 9 11 12.500V10H7z`,
  consumptionReport: `${page}|M5.500 6.500h4|*M7 9h6l-3 4.500z`,
  objectsReport: `${page}|*M9 6.500a1.700 1.700 0 1 0 0 3.400 1.700 1.700 0 0 0 0-3.400z M6 14c0-2.200 1.200-3.400 3-3.400s3 1.200 3 3.400z`,
  productionReport: `${page}|*M6 8h2.500v2.500H6z M9.500 8H12v2.500H9.500z M6 11.500h6V14H6z`,
  stockStatus: "M1.500 5.500h8v9h-8z|M4 5.500V1.500h8.500v9H9.500|M3.500 8.500h4 M3.500 11h4",
  sgr: "M3 6a5 5 0 0 1 8.500-2L13 5.500|*M14.500 3v4.500H10z|M13 10a5 5 0 0 1-8.500 2L3 10.500|*M1.500 13V8.500H6z",
  management: "M1.500 1.500h5v5h-5z|M8 4h3.500v5|M9 9h5.500v5.500H9z|M4 6.500V12h5",
  orders: "M2 4.500 9.500 1.500l4.500 9-7.500 4z|M5 6.500l5-2 M6 9l5-2 M7 11.500l4-2",
  orderStatus: "M4.500 3.500h9.500v11H4.500z|M1.500 1.500H11v2|M1.500 1.500v11h3|M7 7h5 M7 9.500h5 M7 12h3",
  contracts: `${page}|M5.500 7h5|M6 12.500c1-2 2 1 3-.500s1.500-1 2.500-1`,
  deferrals: "M13.500 5A6 6 0 1 0 14 8|*M14.500 1.500V6H10z|M8 4.500V8l2.500 2",
  importData: "M8.500 8.500h6v6h-6z|M3 1.500v7|*M.800 7h4.400L3 10.500z|*M8 2h6.500v3H8z",
  workNorms: "M4 1.500h8 M4 4h8 M4 6.500h8 M4 9h8 M4 11.500h8 M4 14h8",
  perDiem: "*M4.500 2a1.900 1.900 0 1 0 0 3.800 1.900 1.900 0 0 0 0-3.800z M1 11c0-2.700 1.300-4 3.500-4S8 8.300 8 11z|M8.500 12.500H13|*M11.500 9.700l3.500 2.800-3.500 2.800z",
  dashboards: "M1.500 1.500h13v13h-13z|M3.500 11l3-4 2.500 2 3.500-5",
  shareholders: "*M4.500 2a1.900 1.900 0 1 0 0 3.800 1.900 1.900 0 0 0 0-3.800z M1 11c0-2.700 1.300-4 3.500-4S8 8.300 8 11z|M14 8l-5 6.500|M9.600 8.200h1.800v1.800H9.600z M12 12.500h1.800v1.800H12z",
  vehicles: "*M1.500 8 3.500 4h8l3 4v3.500h-13z|M4.300 10.300a1.700 1.700 0 1 0 0 3.400 1.700 1.700 0 0 0 0-3.400z|M11.700 10.300a1.700 1.700 0 1 0 0 3.400 1.700 1.700 0 0 0 0-3.400z",
  etransport: "M3 3h7a2.500 2.500 0 0 1 0 5H6a2.500 2.500 0 0 0 0 5h7|*M1 1.200h3.500v3.500H1z M11.500 11.300H15v3.500h-3.500z",
  intrastat: "M1.500 1.500h5v5h-5z|M9.500 9.500h5v5h-5z|M9.500 3.500h3v4|*M10.500 6h4l-2 2.700z|M6.500 12.500h-3v-4|*M5.500 10h-4l2-2.700z",
  d205: "*M5 1.500a2 2 0 1 0 0 4 2 2 0 0 0 0-4z M1.500 10.500c0-2.600 1.300-4 3.500-4s3.500 1.400 3.500 4z|M9.500 9.500h5 M9.500 12h5 M9.500 14.500h5",
  declarations: "*M8 1.200l6 2v4.500c0 3.500-2.500 5.800-6 7.100-3.500-1.300-6-3.600-6-7.100V3.200z",
  pos: "M2.500 2.500v11 M4.500 2.500v11 M7 2.500v11 M8.500 2.500v11 M11 2.500v11 M13.500 2.500v11",
  zReport: "M3.500 1.500h9v13l-1.500-1-1.500 1-1.500-1-1.500 1-1.500-1-1.500 1z|M6 5h4l-4 5h4",
  labels: "M1.500 8.500 8 2h5.500v5.500L7 14z|M5.500 8.500l3 3",
  firms: "M1.500 1.500h6v13h-6z|M7.500 6h7v8.500h-7z|M3.500 4h2 M3.500 7h2 M3.500 10h2 M10 8.500h2 M10 11.500h2",
  payrollSetup: "M8 5a3 3 0 1 0 0 6 3 3 0 0 0 0-6z|M8 1.500V4 M8 12v2.500 M1.500 8H4 M12 8h2.500 M3.400 3.400l1.800 1.800 M10.800 10.800l1.800 1.800 M12.600 3.400l-1.800 1.800 M5.200 10.800l-1.800 1.800",
  numbering: "M2 4.500l1.500-1V12|M6 5.500c0-2.500 3.500-2.500 3.500 0S6 9 6 12h3.500|M12 4h2.500L13 7c2 0 2 5-1 5",
  users: "*M5.500 2.500a2.200 2.200 0 1 0 0 4.400 2.200 2.200 0 0 0 0-4.400z M1 13c0-3.200 1.700-5 4.500-5S10 9.800 10 13z M11.500 4a1.800 1.800 0 1 0 0 3.600 1.800 1.800 0 0 0 0-3.600z M11 8.500c2.600 0 4 1.500 4 4.500h-4z",
  approvals: "M2.500 2.500h11v11h-11z|M5 8l2.200 2.300L11.200 5.800",
  assistants: "M3 5.500h10v7.500H3z|M8 5.500V3|*M8 1.400a1.200 1.200 0 1 0 0 2.400 1.200 1.200 0 0 0 0-2.400z M5.300 8h1.700v1.700H5.300z M9 8h1.700v1.700H9z|M1.500 8v3 M14.500 8v3",
  apiAccess: "M5.500 4.500 2 8l3.500 3.500 M10.500 4.500 14 8l-3.500 3.500|M9 3 7 13",
  maintenance: "*M6 1.500h4V6h4.500v4H10v4.500H6V10H1.500V6H6z",
  rates: "M4.500 3h7 M4.500 13h7|M12 3.500c-6-3-9 4-7 7.500s6 2 7 1|M2 7h7 M2 9.500h7",
  log: "M8 1.500a6.500 6.500 0 1 0 0 13 6.500 6.500 0 0 0 0-13z|M8 4.500V8l2.500 1.500",
  help: "M5 5.500c0-4 6.500-4 6.500 0 0 2.500-3.300 2.300-3.300 5|*M7.300 12h2v2h-2z",
  about: "M8 1.500a6.500 6.500 0 1 0 0 13 6.500 6.500 0 0 0 0-13z|M8 7v4.500|*M7.200 4h1.700v1.700H7.200z",
  reminders: "*M1.500 5.500h3L9 2v12l-4.500-3.500h-3z|M11 5.500c1.500 1.500 1.500 3.500 0 5 M12.800 3.500c2.500 2.500 2.500 6.500 0 9",
  calculator: "M2.500 1.500h11v13h-11z|*M4.500 3.500h7v2.500h-7z M4.500 7.500h1.700v1.700H4.500z M7.200 7.500h1.700v1.700H7.200z M9.900 7.500h1.700v1.700H9.900z M4.500 10.700h1.700v1.700H4.500z M7.200 10.700h1.700v1.700H7.200z M9.900 10.700h1.700v1.700H9.900z",
  reference: "M8.500 9.500a3 3 0 1 0 6 0 3 3 0 1 0-6 0|M1.500 3.500c0-2.500 8-2.500 8 0v2 M1.500 3.500v8c0 1.500 2.500 2 5 2 M1.500 7.500c0 1 1.500 1.700 3.500 1.900|M11.500 14.500V9 M9.500 11l2-2 2 2",
};
drawings.sheet2 = drawings.sheetReport;

const NS = "http://www.w3.org/2000/svg";
/** One picture by its name, or nothing for a name without one. */
export function icon(name) {
  const drawing = drawings[name];
  if (!drawing) return null;
  const svg = document.createElementNS(NS, "svg");
  svg.setAttribute("viewBox", "0 0 16 16");
  svg.setAttribute("class", "icon");
  svg.setAttribute("aria-hidden", "true");
  for (const part of drawing.split("|")) {
    const path = document.createElementNS(NS, "path");
    const solid = part.startsWith("*");
    path.setAttribute("class", solid ? "solid" : "line");
    path.setAttribute("d", solid ? part.slice(1) : part);
    svg.append(path);
  }
  return svg;
}
export const pictured = (name) => name in drawings;

/** The first column of a table of documents: a lock for what is validated. */
function lockOf(validated) {
  const node = document.createElement("span");
  const text = document.createElement("span");
  text.className = "sr";
  text.textContent = validated ? "●" : "○";
  if (!validated) node.className = "open";
  node.append(text, icon(validated ? "lock" : "draft"));
  return node;
}

export const lockColumn = { title: "St.", class: "state", sort: (d) => Number(d.validated), show: (d) => lockOf(d.validated), tip: (d) => (d.validated ? "Validat" : "Nevalidat") };
