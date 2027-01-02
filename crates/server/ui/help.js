// The help of the program. F1 opens the page of the current screen.
import { app, button, el, open, show } from "./ui.js";

const pages = [
  ["general", "Cum lucrați", [], [
    "Programul cere întâi utilizatorul și parola. Sesiunea se închide după o oră fără activitate sau după douăsprezece ore; formularul deschis rămâne pe ecran și continuați după autentificare.",
    "Prima fereastră arată societățile: alegeți una, verificați data și apăsați Accept. Fără societăți se deschide „Configurare societăți”.",
    "Fiecare ecran este o fereastră. Puteți ține deschise mai multe, le mutați de titlu, le măriți și le micșorați. Escape sau „Ieșire” închide fereastra din față.",
    "„Adaug” deschide un rând nou în tabel și îl completați acolo. „Modific” și „Șterg” devin „Salvez” și „Renunț” cât timp scrieți.",
    "O dată se scrie numai cu cifre: 05022026 sau 0502 pentru anul acesta. Într-o listă scrieți codul sau o parte din nume; săgețile aleg, Enter sau Tab acceptă.",
    "Operațiile devin disponibile după validarea preluării datelor contabile.",
    "Butoanele cu o literă subliniată se apasă cu Alt și litera respectivă. Enter, Tab și săgeata în jos trec la câmpul următor.",
    "Butonul „Filtre >>” arată perioada, filtrele și coloanele extinse ale unui ecran. Casetele de sub tabel caută pe măsură ce scrieți.",
    "Deasupra fiecărui tabel găsiți: căutare, filtrare, copiere și lipire a unei înregistrări, export (XLSX, CSV, TXT, XML), imprimare, numerotarea liniilor și ascunderea soldurilor zero.",
    "„Intervalul de operare” din antet este al listelor cu operații. Fiecare situație are perioada ei: pornește pe luna curentă, iar luna, anul și săgețile de lângă date o schimbă.",
    "Butoanele folosite mai rar stau în lista „Mai multe” de la capătul rândului. În Întreținere BD, pagina General, le puteți scoate pe toate la vedere.",
    "Dacă închideți o fereastră cu date nesalvate, programul întreabă dacă păstrați modificările. „Da” salvează, „Nu” renunță, Escape rămâne pe loc.",
    "Taste: F1 ajutor, F3 intrări, F4 ieșiri, F5 casă, F6 bancă, F7 salarii, F8 calculator, F9 articole, F11 furnizori, F12 clienți. Ctrl+Enter într-o listă restrânge opțiunile.",
  ]],
  ["company", "Societăți și configurare", ["firms", "companyInfo", "autoAccounts", "settings", "branches"], [
    "„Configurare societăți” adaugă și modifică societățile. O societate blocată nu se poate alege pentru lucru; o deblocați tot de aici.",
    "„Informații generale” ține tipul contabilității, TVA la încasare, sediul, domiciliul fiscal și metoda de descărcare din stoc.",
    "„Conturi automate” spune ce conturi folosește programul: conturile de terți, de casă, bancă și deconturi.",
    "„Setări diverse” schimbă închiderile, explicațiile articolelor contabile, scadențele, opțiunile de stoc și indicele de filială. Perioada fiscală TVA și metoda de descărcare din stoc se schimbă în „Informații generale”.",
  ]],
  ["users", "Utilizatori și drepturi", ["users", "log"], [
    "Un utilizator de tip Admin are toate drepturile. Ceilalți primesc pe rând: adăugare, modificare, ștergere, validare, devalidare, încasare și plată.",
    "Puteți închide unui utilizator opțiuni din meniu și societăți întregi. Serverul refuză operația, nu doar ecranul.",
    "Lunile închise, configurarea utilizatorilor, întreținerea bazei de date și jurnalele sunt doar pentru Admin.",
    "Un utilizator fără parolă nu se poate autentifica. Parola proprie se schimbă din antet, cu parola actuală.",
  ]],
  ["saga", "Preluare societăți din SAGA C", ["saga"], [
    "Închideți programul SAGA C, apoi alegeți „Preluare din SAGA C”. Programul găsește singur dosarul, de obicei C:\\SAGA C.3.0, și arată societățile din el.",
    "Bifați societățile și apăsați „Preiau societățile bifate”. Se preiau conturile, soldurile, articolele contabile, terții, articolele, documentele cu plățile lor, stocurile, imobilizările, salariații, statele de salarii și setările.",
    "La sfârșit se compară rulajul fiecărui cont în fiecare lună cu cel din SAGA C. Dacă un singur cont diferă, preluarea se oprește și nu rămâne nimic pe jumătate.",
    "Fișierele SAGA C sunt numai citite. Puteți lucra mai departe în SAGA C și puteți face preluarea din nou: programul înlocuiește societatea preluată, după o arhivă, sau face încă una, cum alegeți.",
    "Din SAGA WEB: o arhivă ZIP descărcată de acolo se alege ca orice arhivă și aduce tot istoricul. Arhiva nu conține denumirea societății, deci o scrieți dumneavoastră.",
    "Fără arhivă: deschideți societatea nouă și apăsați „Citesc cu o cheie de acces...”. Vin terții, articolele, gestiunile, soldurile și stocurile de la începutul lunii alese, nu și facturile, plățile sau salariile. Nu se scrie nimic până nu apăsați „Scriu în societate”. Programul nu scrie cheia în niciun fișier. Nicio cale nu a fost încercată încă cu o societate reală din SAGA WEB: comparați rezultatul cu cel de acolo.",
    "Raportul spune ce nu s-a preluat. Parolele utilizatorilor nu se preiau, iar dintre declarațiile salvate vin numai cele 300.",
    "„Legătura cu SAGA C”, în partea de jos a ferestrei, ține societatea deschisă la fel în amândouă programele. „Numai citire” aduce aici ce s-a schimbat în SAGA C; „Citire și scriere” trimite acolo și ce lucrați aici, și are nevoie de motorul Firebird care se instalează cu SAGA C.",
    "Închideți programul SAGA C și apăsați „Verific ce s-a schimbat”, apoi „Sincronizez acum”. Dacă o înregistrare s-a schimbat în amândouă programele, alegeți care rămâne. Până atunci nu trece nimic.",
    "„Fac o arhivă pentru SAGA C...” scrie registrele de aici într-o arhivă pe care o restaurați în SAGA C.",
  ]],
  ["opening", "Solduri și stocuri de început", ["opening", "openingStock"], [
    "Alegeți luna de începere, completați soldurile inițiale și sumele precedente și validați. Totalurile trebuie să fie egale.",
    "Pentru terți: preluați totalurile în 401 și 4111, validați, introduceți facturile neachitate cu data lor din trecut în Intrări și Ieșiri și validați-le. Apoi devalidați preluarea, apăsați „Solduri terți din facturi” și validați din nou.",
    "„Preluare din altă societate” aduce conturile, soldurile, terții și facturile neachitate.",
    "Stocurile inițiale stau într-un singur tabel: gestiunea, articolul, stocul, prețul de achiziție și prețul de vânzare. Luna de începere poate fi mai târzie decât cea a datelor contabile, dar nu o lună închisă. „Validez” validează tot tabelul.",
  ]],
  ["documents", "Intrări și ieșiri", ["purchases", "sales"], [
    "Salvați antetul, adăugați liniile, apoi validați. Validarea face articolele contabile și blochează documentul.",
    "Un document validat se devalidează înainte de modificare. Plățile și încasările se înregistrează din butonul „Plată” sau „Încasare”.",
    "Partenerul blocat nu se poate folosi; cel „cu avertizare” cere confirmare.",
  ]],
  ["treasury", "Casă, bancă și deconturi", ["cash", "bank", "advances", "cashFx", "advancesFx", "bankFx"], [
    "Alegeți contul, adăugați linii și bifați documentele pe care le stinge suma. Conturile oferite vin din „Conturi automate”.",
    "Un cont 542 ține fie lei, fie valută. Avansul în valută al unei persoane stă pe un analitic separat și se operează în „Deconturi - valută”.",
  ]],
  ["stock", "Stocuri și producție", ["warehouses", "items", "transfers", "consumption", "production", "stocktaking", "objectUse", "disassembly", "specialOperations", "adjustments", "priceChanges"], [
    "Gestiunile și articolele se adaugă din „Fișiere”. Marfa intră prin „Intrări” și iese prin „Ieșiri”.",
    "Din „Operații” faceți transferurile, bonurile de consum și bonurile de producție, iar din „Alte operații cu stocuri” inventarierea, darea în folosință a obiectelor de inventar, dezmembrările și schimbarea prețului de vânzare.",
    "La un bon salvați antetul, adăugați liniile și apoi validați.",
    "„Situație stocuri”, din „Situații - Listări”, arată stocurile pe gestiuni. Stocurile de început se introduc din Administrare, „Preluare stocuri inițiale”.",
  ]],
  ["payroll", "Salarii și concedii", ["employees", "payroll", "payrollSetup", "leaves", "incomes", "reges"], [
    "Salariații se adaugă din „Fișiere”, „Salariați”. Sub listă, pentru salariatul ales, scrieți ultima zi de lucru și persoanele în întreținere.",
    "Înaintea primului stat verificați în „Configurare salarii” salariul minim, conturile, sărbătorile și sporurile permanente.",
    "Statul lunii se face din „State salarii” (F7): „Adaug”, apoi luna. Celulele galbene se modifică cu dublu clic, iar „Detalii” deschide linia întreagă.",
    "„Validez” face nota contabilă, apoi „Plată” înregistrează plățile. „Tipărire” scoate statul de plată și fluturașii, iar „Declarația unică 112” face declarația.",
    "Concediile medicale, de odihnă și celelalte se introduc din butonul „Concedii” din „Salariați” sau din „State salarii”.",
    "Zilierii, drepturile de autor, arenda și REGES sunt în „Diverse”, la „Altele”.",
  ]],
  ["assets", "Imobilizări", ["assets"], [
    "În „Lista imobilizărilor” apăsați „Adaug” și completați denumirea, data, valoarea și clasa. Clasa completează durata și conturile.",
    "Modernizările, reevaluările, suspendările, casările și vânzările se adaugă în a doua pagină și au efect numai după „Validez”.",
    "Amortizarea lunii se înregistrează la „Închidere lună”. „Plan amortizare” arată lunile următoare, iar „Registrul imobilizărilor” situația la o dată.",
    "„Fișa” și „Recepție” tipăresc fișa mijlocului fix și procesul verbal de recepție.",
  ]],
  ["reports", "Situații", ["sheet", "balance", "ledger", "journal", "inventory", "supplierStatement", "customerStatement", "stockStatus", "itemCard", "purchasesReport", "salesReport", "consumptionReport", "objectsReport", "productionReport", "management"], [
    "Situațiile sunt în meniul „Situații - Listări”: fișe de cont, balanțe, cartea mare, registre, situații de furnizori, clienți, stocuri, vânzări și aprovizionări.",
    "Perioada se alege cu cele două date, sau cu luna, anul și săgețile de lângă ele.",
    "„Tipărire” scoate situația pe hârtie, iar „Export date” o salvează ca XLSX, CSV, TXT sau XML.",
  ]],
  ["closing", "Închidere lună", ["closing"], [
    "Validați pe rând operațiile cerute, apoi închiderea lunii. „N.C.” arată articolele generate, „Devalidez” le șterge.",
    "O lună închisă o redeschide doar un Admin.",
  ]],
  ["numbering", "Numere și serii", ["numbering"], [
    "O plajă are tipul documentului, anul, primul și ultimul număr și, opțional, utilizatorul. Literele de la început sunt seria.",
    "Când există o plajă potrivită, documentele noi fără număr îl iau din ea. Plaja utilizatorului are prioritate.",
    "„Decizia de numerotare” tipărește plajele bifate.",
  ]],
  ["maintenance", "Întreținerea bazei de date", ["maintenance"], [
    "Salvați des. Arhivele stau în folderul de date, în „salv_bd”, și pot fi copiate și într-un al doilea loc.",
    "Restaurarea verifică arhiva înainte și păstrează o copie a datelor înlocuite.",
    "„Modificare coduri” mută înregistrările de la un cod la altul. Faceți întâi o salvare.",
  ]],
  ["anaf", "Declarații: verificare, PDF, semnare", ["vat", "declarations", "saft", "statements"], [
    "„Generare PDF” deschide formularul oficial al ANAF, completat, cu Adobe Reader. În el puteți modifica sumele. Apoi apăsați butonul de validare din formular și salvați-l. Dacă apare sus o bară galbenă, alegeți „Trust this document always”.",
    "Înainte de deschidere programul arată ce lipsește sau ce nu se potrivește. Ce modificați în formular nu se schimbă și în program.",
    "Un formular validat și salvat în dosarul lui apare în „Declarații ANAF”. Unul modificat rămâne în dosar și după o nouă generare, cu „modificat” în nume.",
    "„Generare XML” face fișierul declarației, pentru declarațiile cu foarte multe rânduri sau când nu aveți Adobe Reader. Unde ecranul nu are butonul, el este în mesajul de dinaintea formularului. Cu DUKIntegrator, programul gratuit al ANAF, fișierul se și verifică.",
    "„Pregătesc DUKIntegrator” apare la prima „Generare XML” și în Administrare, Întreținere BD, pagina General. Programul îl aduce de la ANAF, cu Java pentru el, cam 80 MB, o singură dată.",
    "O declarație fără erori și atenționări se deschide singură în fereastra DUKIntegrator, pentru semnare: scrieți PIN-ul tokenului și apăsați „Validare + creare PDF semnat”. PDF-ul apare în dosarul care se deschide odată cu ea. Puteți opri deschiderea în pagina General. Depunerea se face din SPV.",
    "Fereastra se deschide numai pe calculatorul programului, nu și când el rulează ca serviciu. Altfel descărcați fișierul și semnați-l pe calculatorul dvs.",
    "Bilanț: butonul „...” al unui rând arată formula lui, de exemplu (5121, d) + (531, d) - r9. O formulă modificată rămâne la societate; „Actualizare formule” le readuce pe cele standard și șterge sumele scrise de mână.",
    "Bilanțul are nevoie de o arhivă ZIP cu documentele scanate: atașați-o cu butonul din formularul ANAF. Pe Linux o alegeți în ecranul bilanțului.",
  ]],
  ["filings", "Declarații ANAF", ["filings"], [
    "Din „Diverse”, „Declarații ANAF”, vedeți într-o singură listă declarațiile societății: cele făcute cu „Generare XML” și cele din dosarul urmărit, ales în „Setări”.",
    "Fișierele unei declarații, de același fel și din aceeași perioadă, stau pe un singur rând, cu cel mai nou dintre ele. Pentru încă o depunere din aceeași perioadă, de exemplu o rectificativă, programul cere o bifă.",
    "1. Apăsați „Actualizare” dacă declarația nu apare. Cu „Toate societățile” vedeți declarațiile tuturor societăților.",
    "2. Bifați declarațiile și apăsați „Validez și semnez”. Fără bifă se lucrează cu rândul ales. Windows sau programul tokenului vă cere PIN-ul; LibreConta nu îl vede.",
    "3. Apăsați „Depun la ANAF”, citiți lista și confirmați. Depunerea este un act oficial și nu se poate lua înapoi din program.",
    "4. Apăsați „Recipisa” după ce ANAF o dă. Cele în așteptare se descarcă și singure la deschiderea ecranului.",
    "La „Depunere nesigură” verificați întâi în pagina „SPV” dacă declarația a ajuns și depuneți din nou numai dacă lipsește.",
    "„Respinsă” înseamnă că ANAF nu a primit-o: citiți motivul în „Stare document”, îndreptați-l și depuneți din nou.",
    "Semnarea și depunerea din program merg numai pe Windows, la calculatorul programului. În rest: „Validez fără semnătură”, semnați și depuneți la ANAF, apoi „Scriu ID-ul recipisei”.",
    "Celelalte acțiuni sunt în „Mai multe” și la clic dreapta pe rând. Mesajele din SPV se citesc numai când apăsați „Actualizez mesajele”.",
  ]],
  ["network", "Mai multe calculatoare", [], [
    "Programul se instalează pe un singur calculator. În Întreținere BD, pagina Client-Server, alegeți „Rețeaua firmei”.",
    "Celelalte calculatoare deschid în browser adresa din acea pagină. Fiecare om are utilizatorul lui.",
    "Dacă salvați o înregistrare pe care altcineva a schimbat-o între timp, programul întreabă întâi și spune cine a schimbat-o.",
    "Datele trec necriptate prin rețea. Nu deschideți accesul din internet.",
  ]],
  ["import", "Import din fișiere XML, DBF, CSV", ["importData"], [
    "Se importă fișiere XML (facturi, încasări, plăți, furnizori, clienți, articole) și fișiere DBF sau CSV pentru nomenclatoare.",
    "Previzualizarea arată ce se va adăuga și erorile de pe fiecare rând. Facturile importate rămân nevalidate.",
    "Un import se poate anula. Documentele validate se devalidează întâi.",
  ]],
  ["reminders", "Memento", ["reminders"], [
    "Adăugați termene cu numărul de zile de avertizare. Puteți activa termenele declarațiilor uzuale și avertizarea facturilor scadente.",
    "Alertele apar pe ecranul societăților și în „Memento”.",
  ]],
];

async function help(root) {
  const topic = app.helpTopic === "help" || !app.helpTopic ? "general" : app.helpTopic;
  const page = pages.find(([key, , screens]) => key === topic || screens.includes(topic)) ?? pages[0];
  show(root, "Manual de utilizare",
    el("div", { class: "bar" }, ...pages.map(([key, title]) => button(title, async () => {
      app.helpTopic = key;
      await open("help");
    }, { "aria-pressed": String(key === page[0]) }))),
    el("article", { class: "help" }, el("h2", {}, page[1]), ...page[3].map((text) => el("p", {}, text))));
}

export const helpScreens = { help };
