<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="crates/server/ui/logo-dark.svg">
    <img src="crates/server/ui/logo.svg" alt="LibreConta, software de contabilitate" width="460">
  </picture>
</p>

<p align="center">
  <strong>Contabilitate cu sursă deschisă pentru România, pe calculatorul dumneavoastră.</strong><br>
  Intrări, ieșiri, stocuri, salarii, declarații și bilanț. Scris în Rust, sub licența AGPL-3.0-or-later.
</p>

<p align="center">
  <a href="README.en.md">English</a>
</p>

<p align="center">
  <img src="docs/screens/main/light-and-dark.png" alt="Fereastra Ieșiri din LibreConta, jumătate pe tema luminoasă și jumătate pe cea întunecată" width="100%">
</p>

LibreConta este un program de contabilitate gratuit pentru firmele din România. Are fereastra lui, o temă luminoasă și una
întunecată, codul lui și baza lui de date. Contabilitatea stă în fișiere pe calculatorul dumneavoastră: fără cloud și fără
cont la vreun serviciu. Societățile din SAGA C se preiau cu un clic, iar balanțele se compară înainte să începeți.

> [!WARNING]
> **Este o previzualizare.** Niciun contabil nu a verificat programul, nu a rulat cu datele unei firme reale, iar pe
> un Windows adevărat a fost doar pornit, nu și încercat. Lucrați o vreme și în programul de acum și comparați, înainte de a-i
> încredința contabilitatea. Vedeți [Limite](#limite).

## Cuprins

- [Capturi de ecran](#capturi-de-ecran)
- [Ce face](#ce-face)
- [Cât este gata](#cât-este-gata)
- [Instalare pe Windows](#instalare-pe-windows)
- [Primii pași](#primii-pași)
- [Preluare din SAGA C](#preluare-din-saga-c)
- [Legătura cu SAGA C](#legătura-cu-saga-c)
- [Mai multe calculatoare și server](#mai-multe-calculatoare-și-server)
- [API și asistenți AI](#api-și-asistenți-ai)
- [Declarații](#declarații)
- [Conectarea la ANAF](#conectarea-la-anaf)
- [Datele dumneavoastră](#datele-dumneavoastră)
- [Ce pleacă de pe calculator](#ce-pleacă-de-pe-calculator)
- [Limite](#limite)
- [Rulare din sursă](#rulare-din-sursă)
- [Construirea instalatorului de Windows](#construirea-instalatorului-de-windows)
- [Cum este așezat codul](#cum-este-așezat-codul)
- [Teste](#teste)
- [Cum puteți ajuta](#cum-puteți-ajuta)
- [De unde se știe cum trebuie să lucreze](#de-unde-se-știe-cum-trebuie-să-lucreze)
- [Licență](#licență)

## Capturi de ecran

Societatea din imagini este inventată. Imaginile arată ecranele așa cum le desenează programul; pe Windows ele stau în
fereastra lui. Mai multe sunt în [docs/screens](docs/screens).

| Intrări, tema luminoasă | Intrări, tema întunecată |
|:---:|:---:|
| ![Intrări pe tema luminoasă](docs/screens/main/purchases-light.png) | ![Intrări pe tema întunecată](docs/screens/main/purchases-dark.png) |
| **Meniul, cu tastele lui** | **Balanța de verificare** |
| ![Meniul Operații](docs/screens/main/menu.png) | ![Balanța de verificare pe martie 2026](docs/screens/main/trial-balance.png) |
| **O factură înainte de tipărire: hârtia rămâne albă** | **Profitul pe luni** |
| ![Fereastra de tipărire cu o factură](docs/screens/main/invoice.png) | ![Graficul și tabelul profitului lunar](docs/screens/main/dashboard.png) |
| **Autentificarea, pe amândouă temele** | **Despre** |
| ![Fereastra de autentificare pe tema luminoasă și pe cea întunecată](docs/screens/main/login.png) | ![Fereastra Despre LibreConta](docs/screens/main/about.png) |

## Ce face

**Contabilitate.** Plan de 584 de conturi, solduri inițiale, articole contabile simple și compuse, fișa contului, balanță de
verificare, Cartea Mare, registrul jurnal și registrul inventar, închidere de lună care se poate anula.

**Comercial.** Intrări și ieșiri în lei și în valută, cheltuieli de transport în prețul mărfii, avize, discounturi, comenzi,
contracte, cecuri, cheltuieli și venituri în avans, vânzare rapidă, rapoarte Z, etichete, situații de terți, documente pe
hârtie și prin e-mail. NIR-ul arată costul care intră în stoc, și cu taxa vamală, comisionul și acciza.

**Casă și bancă.** Registre în lei și în valută și importul extraselor: MT940, camt.053, BT, BCR, ING, Raiffeisen, Revolut,
Wise, PayPal, curieri și tabele simple. Fișiere de plăți pentru bănci: pain.001, BT, BCR, BRD, ING, UniCredit.

**Stocuri.** FIFO, LIFO, cost mediu și inventar intermitent. Gestiuni cantitativ-valorice, global-valorice sau la preț de
vânzare. Rețete, producție, comenzi de producție cu predări parțiale, inventariere, transferuri, loturi și serii.

**Salarii.** Salariați, pontaj, state lunare, toate felurile de concedii, tichete și avantaje, sporuri, ore suplimentare,
condiții speciale de muncă, rețineri, calculator de salariu (brut, net și cost), administratori și colaboratori, zilieri,
drepturi de autor, arendă, contracte de sportivi și de asociere, registrul REGES, adeverințe.

**Imobilizări.** Clasele din HG 2139/2004, amortizare, modernizare, reevaluare, casare și vânzare.

**Vânzări online.** Comenzile și stocul magazinelor online, linkuri de plată, rapoarte Booking.com, Amazon, Stripe, eMAG, Uber
și Bolt, și bonuri pentru casa de marcat prin FiscalNet, FiscalWire, DxPrint, SuccesM7DRV și Fisco.

**Fișiere fiscale.** e-Factura, e-Transport, Intrastat, SAF-T (D406), declarațiile obișnuite și situațiile financiare anuale.
Lista întreagă este la [Declarații](#declarații).

**Și altele.** Asociați și dividende, mașini, diurne, norme de lucru, situații manageriale, memento, numere și serii, fișiere
atașate, import și export (CSV, XLSX, XLS, DBF, XML).

**Societăți și utilizatori.** Contabilitate separată pentru fiecare societate. Utilizatorii au parole, drepturi și tipuri
(oaspete, vânzare, agent), iar fiecare modificare rămâne în jurnal. Cine salvează o înregistrare schimbată între timp de
altcineva este întrebat întâi. Un utilizator nou se adaugă într-un singur formular: parola de două ori, cu regula ei lângă ea,
și drepturile. Fiecare își poate porni un al doilea pas la intrare, cu un cod de pe telefon.

## Cât este gata

Programul se măsoară după o listă de 3.243 de funcții, în [docs/parity/parity.csv](docs/parity/parity.csv). Ele au fost
adunate din manualul unui program consacrat și din urmărirea lui la lucru; documentele îi spun programul de referință.

| Stare | Funcții | Ce înseamnă |
|---|---|---|
| făcut | 2.984 | comparat cu programul de referință, sau destul de simplu ca să nu fie nevoie |
| făcut, de confirmat | 210 | făcut după manual, încă necomparat; coloana `de_verificat` spune la ce trebuie privit |
| făcut în parte | 14 | nota spune ce parte lipsește |
| nefăcut | 10 | mai ales fișiere al căror format nu are o descriere publică |
| fără obiect | 25 | servicii ale producătorului, reguli care nu mai sunt în vigoare, pași de care programul nu are nevoie |

Un test ține tabelul acesta egal cu lista. Unde LibreConta diferă intenționat, [docs/observations.md](docs/observations.md)
spune cum și de ce.

## Instalare pe Windows

Instalatorul fiecărei versiuni este la https://gitlab.com/LibreConta/libreconta/-/releases. Programele pentru Linux (x86_64 și
aarch64) și pentru macOS, neîncercat încă pe un Mac, nu stau încă acolo: se construiesc cu
[installer/unix/build.sh](installer/README.md). Pașii lor sunt în `CITESTE-MA.txt` din arhivă; ecranele se deschid în browser.

Aveți nevoie de Windows 10 sau mai nou, pe 64 de biți. Nu se cer drepturi de administrator.

1. Luați `LibreConta-<versiune>-instalare.exe` din [versiuni](https://gitlab.com/LibreConta/libreconta/-/releases), sau
   [construiți-l](#construirea-instalatorului-de-windows).
2. Comparați suma lui de control cu cea din textul versiunii sau din [release/SHA256SUMS.txt](release/SHA256SUMS.txt): `certutil -hashfile <fișier> SHA256`.
3. Porniți-l. Instalatorul nu are semnătură digitală, așa că Windows avertizează despre un editor necunoscut: „Mai multe
   informații”, apoi „Rulați oricum”.
4. Porniți LibreConta din meniul Start.

Programul stă în `%LOCALAPPDATA%\Programs\LibreConta`, iar datele în `%LOCALAPPDATA%\LibreConta`. La dezinstalare datele rămân.

`LibreConta.exe` este un singur proces, care ține și fereastra, și programul. Ecranele din fereastră sunt desenate de
WebView2, o parte din Windows 11 și din aproape orice Windows 10; Managerul de activități îi arată procesele sub LibreConta.
Unde lipsește, programul o spune, oferă instalarea ei și vă lasă să lucrați până atunci în browser.

**De la TheOSAGA.** Programul s-a numit așa până la versiunea 0.1.0. Instalatorul scoate programul vechi și dă dosarului cu
date numele nou, cu tot ce este în el.

Aceleași lucruri, pe scurt, sunt în [CITESTE-MA.txt](installer/windows/CITESTE-MA.txt), care vine cu programul.

## Primii pași

1. **Alegeți parola** utilizatorului ADMIN: cel puțin 8 caractere, nu numai cifre.
2. **Aduceți societățile.** Programul întreabă dacă ați lucrat în SAGA C și le preia. „Nu” începe cu o societate nouă.
3. **La o societate nouă**, scrieți denumirea și codul fiscal, apoi soldurile inițiale în „Preluare date contabile”, și
   apăsați „Validare”. Atunci se deschide restul meniului.
4. **Lucrați.** Înregistrările se scriu direct în rândul tabelului. Enter și Tab trec la câmpul următor, iar o dată se poate
   scrie `05022026`.
5. **Închideți luna** din Operații, „Închidere lună”.
6. **Salvați des:** Administrare, „Întreținere BD”.

Luna sau soarele din dreapta sus schimbă tema. La prima pornire se ia tema sistemului. Paginile tipărite sunt la fel pe
amândouă.

| Tasta | Deschide | Tasta | Deschide |
|---|---|---|---|
| F1 | Ajutor | F7 | State salarii |
| F3 | Intrări | F8 | Calculator |
| F4 | Ieșiri | F9 | Articole |
| F5 | Registru de casă | F11 | Furnizori |
| F6 | Jurnal de bancă | F12 | Clienți |

Alt cu litera subliniată apasă acel buton sau deschide acel meniu. Escape închide fereastra din față.

## Preluare din SAGA C

LibreConta citește singur fișierele bazei de date SAGA C 3.0 (Firebird 3), fără Firebird și fără niciun export.

- Închideți SAGA C, apoi alegeți Administrare, „Preluare din SAGA C”. Programul găsește dosarul obișnuit și arată societățile
  din el.
- Se preiau: conturile, articolele contabile, terții, articolele, documentele cu plățile lor, stocurile, imobilizările,
  statele de salarii și setările.
- Nu se preiau: utilizatorii cu parolele lor, declarațiile salvate în afară de cele 300, și tabelele pe care le numește raportul preluării.
- La sfârșit se compară rulajul fiecărui cont, în fiecare lună, cu cel din datele vechi. Dacă unul diferă, nu se preia nimic.
- La preluare fișierele SAGA C sunt numai citite. Puteți lucra mai departe acolo și puteți face preluarea din nou mai târziu: datele mai
  noi înlocuiesc societatea, după o arhivă.
- Se iau și arhivele ZIP făcute de SAGA C: una, sau un dosar cu mai multe, din care alegeți după dată. O arhivă nu conține
  denumirea societății, așa că programul o cere.

**Din SAGA WEB** (web.sagasoft.ro) sunt două căi. Cu o arhivă descărcată de acolo vine tot istoricul, ca mai sus. Cu o cheie de
acces vin terții, articolele, gestiunile, soldurile și stocurile de la începutul unei luni, fără facturi, plăți și salarii.
LibreConta numai citește din SAGA WEB: [docs/saga-web.md](docs/saga-web.md).

LibreConta nu este făcut, avizat sau susținut de SAGA Software SRL, producătorul SAGA C.

## Legătura cu SAGA C

O societate preluată poate rămâne și în SAGA C. Pentru fiecare societate alegeți „Oprit”, „Numai citire” sau „Citire și
scriere”. La „Citire și scriere”, ce lucrați în LibreConta ajunge în SAGA C. Programul scrie într-o copie a bazei de date, o
compară și abia apoi o pune în loc. SAGA C trebuie închis cât se scrie. Se scrie numai în versiunea 3.0.607 și numai cu
motorul Firebird care se instalează cu SAGA C. Se poate face și o arhivă pe care SAGA C să o restaureze. Citiți limitele
înainte de a porni legătura: [docs/punte-saga.md](docs/punte-saga.md).

## Mai multe calculatoare și server

Programul rulează pe un singur calculator, iar celelalte îl folosesc din browser. La început răspunde numai calculatorului lui.
Un administrator alege în Administrare, „Întreținere BD”, pagina „Client-Server”: numai acest calculator, rețeaua firmei, sau
și din internet cu HTTPS (legătura criptată). Certificatul HTTPS îl poate lua programul, gratuit, de la Let's Encrypt. Puteți
folosi și certificatul firmei, sau un proxy (un program așezat în față, care face HTTPS). Schimbarea contează imediat.
Programul poate porni și odată cu calculatorul. Cât este permisă rețeaua, el merge mai departe și după ce îi închideți
fereastra, fără să îl porniți din nou. Pașii pentru un server sunt în [docs/server.md](docs/server.md).

> [!CAUTION]
> În rețeaua firmei, fără HTTPS, nimic nu este criptat. Cine ascultă în acea rețea poate citi parole și salarii. Din internet
> programul răspunde numai cu HTTPS. Nu trimiteți din router portul 7340.

## API și asistenți AI

Alte programe lucrează cu LibreConta prin API (interfața pentru programe): un magazin online, un ERP sau un script. Cheile le
face un Admin, iar o cheie nu poate mai mult decât utilizatorul ei. Un asistent AI, ca Claude sau Codex, lucrează prin MCP (un
standard prin care un asistent folosește funcțiile unui program). La început numai citește. Validarea, ștergerea, plățile și
trimiterea la ANAF așteaptă hotărârea unei persoane. Nicio cheie nu deschide setările programului. Vedeți
[docs/api.md](docs/api.md).

## Declarații

| Fel | Fișiere |
|---|---|
| Facturi și transport | e-Factura, e-Transport, Intrastat |
| Declarații | D100, D101, D107, D112, D177, D205, D300, D301, D390, D392, D394, D398, D700, D710 |
| Fișier de audit | SAF-T D406 |
| Situații financiare anuale pe 2025 | S1002, S1003 și S1005, cu notele lor explicative |

Programul scrie fișierele și le verifică. De semnat și de depus hotărăște numai o persoană, cu certificatul ei: din ecranul
„Declarații ANAF” sau, ca până acum, în DUKIntegrator, programul gratuit al ANAF, și pe site-ul ANAF.

**„Declarații ANAF”** (meniul Diverse, din versiunea 0.6.1) ține la un loc declarațiile fiecărei societăți:

- le vede pe toate din dosarul societății și, dacă un Admin îl alege, dintr-un dosar în care scriu alte programe;
- „Validez și semnez” și „Depun la ANAF” lucrează cu mai multe declarații odată. Înainte de depunere vedeți lista lor și spuneți da;
- după depunere aduce starea și recipisa. Recipisa rămâne în contabilitatea societății, deci și în arhivele ei;
- pagina „SPV” arată mesajele din Spațiul Privat Virtual;
- o declarație nu pleacă de două ori fără să știți. Dacă legătura se rupe la mijloc, programul spune că depunerea este nesigură;
- numele semnatarului este citit din PDF. Semnătura o verifică ANAF la depunere, nu programul.

Semnarea și depunerea din program merg pe Windows, pe calculatorul cu LibreConta și cu tokenul. PIN-ul îl cere Windows sau programul
tokenului; LibreConta nu îl vede. În celelalte cazuri descărcați PDF-ul, îl semnați și îl depuneți pe site-ul ANAF, apoi scrieți ID-ul
primit, iar programul urmărește starea. Depunerea nu a fost încercată încă cu un certificat real.

**„Generare PDF” deschide formularul editabil al ANAF** (din versiunea 0.6.2), completat cu sumele declarației. În el puteți modifica
sumele, apoi apăsați butonul lui de validare și îl salvați. Aveți nevoie de Adobe Acrobat Reader, pentru Windows sau macOS: alte
programe și browserele nu deschid aceste formulare. Noi nu le-am încercat încă în Adobe Reader, numai într-un alt program, care nu
rulează validarea.

- Formularul vine de la ANAF la prima folosire, cel pentru perioada declarației, și este verificat cu o sumă de control.
- O declarație cu lipsuri sau greșeli se deschide și ea. Programul arată înainte lista lor: completați-le în formular sau în program.
- Ce modificați în formular nu ajunge în contabilitate. Corectați și în program, altfel cele două nu mai sunt la fel.
- Un formular pe care l-ați modificat și salvat nu este suprascris la o nouă generare. Rămâne alături, cu „modificat” în nume.
- De pe alt calculator primiți o arhivă cu două fișiere. Scoateți-le în același dosar și deschideți fișierul `.xdp`.
- Un formular validat și salvat în dosarul lui apare în „Declarații ANAF”. Unul salvat pe alt calculator nu apare acolo.
- Când formularul nu poate fi luat (fără internet, sau pentru o lună mai veche) ori nu aveți Adobe Reader, „Generare XML” este în
  mesajul programului.
- Pe Linux, pe telefon și pe tabletă nu există un Adobe Reader care să le deschidă. Acolo rămân „Generare XML” și PDF-ul făcut de
  DUKIntegrator.

Declarațiile 112, 205, 390, 394 și 406 au și „Generare XML”, pentru fișierele cu foarte multe rânduri.

**DUKIntegrator se pregătește dintr-un buton** (din versiunea 0.6.1), la prima „Generare XML” sau în Administrare, „Întreținere BD”, pagina „General”.
LibreConta îl aduce atunci de la ANAF, împreună cu un Java numai pentru el, cam 80 MB. Nu aveți nimic de instalat. De atunci:

- „Generare XML” verifică declarația și, dacă nu are erori sau atenționări, deschide fereastra de semnare cu ea și dosarul în care
  apare PDF-ul semnat;
- PDF-ul făcut de el este încheiat: nu se mai poate modifica;
- cel mult o dată pe zi, la o verificare, se caută versiuni noi la ANAF. Fără internet se folosesc cele descărcate.

Fereastra de semnare se deschide numai pe calculatorul programului și nu când el rulează ca serviciu. În celelalte cazuri descărcați
fișierul și semnați-l pe calculatorul dumneavoastră. Dacă aveți deja DUKIntegrator și Java, puteți alege dosarul lui.

Cotele, salariile minime și formularele sunt cele din ziua în care a fost construit programul, scrisă în Ajutor, „Despre”.

## Conectarea la ANAF

e-Factura și e-Transport merg prin SPV, spațiul privat virtual de la ANAF. Fiecare birou își înregistrează la ANAF o aplicație
proprie, o singură dată pentru toate societățile lui. Un asistent în patru pași vă duce până la capăt: contul, aplicația, cele
două coduri și certificatul digital. Un Admin îl găsește în Diverse, Altele, „e-Facturi”, pagina „Configurare”. Fără conectare,
programul scrie fișierele și le încărcați dumneavoastră în SPV. Pe un server cu HTTPS, adresa de răspuns este cea a serverului:
[docs/server.md](docs/server.md#adresa-de-răspuns-pentru-anaf).

## Datele dumneavoastră

Totul este într-un singur dosar: `%LOCALAPPDATA%\LibreConta` pe Windows, sau cel pe care îl dați cu `--data`.

| În dosar | Ce este |
|---|---|
| `0001/registre.db` | contabilitatea societății 0001, câte un fișier SQLite pentru fiecare societate |
| `societati.db` | lista societăților |
| `utilizatori.db` | utilizatorii, drepturile lor și jurnalul a ceea ce nu ține de nicio societate |
| `salv_bd/` | arhivele făcute de program |
| `sterse/` | societățile șterse; nimic nu dispare pe loc |
| `automatizari.db` | cheile pentru programe și asistenți (numai amprenta lor), mesajele către alte programe și lista „De aprobat” |
| `retea.json`, `certificat/` | setările de rețea și certificatul HTTPS |
| `programe/` | formularele ANAF, DUKIntegrator și Java pentru el, dacă l-ați pregătit; se pot descărca din nou oricând |
| `0001/punte.db`, `0001/punte/` | legătura cu SAGA C, copiile bazei de date de acolo și arhivele făcute pentru SAGA C |

- **Copii de siguranță.** Faceți arhivele din program. O arhivă are contabilitatea unei societăți, nu și utilizatorii sau cheile.
  Nu țineți dosarul în OneDrive, Dropbox sau altă sincronizare: două calculatoare care scriu în el pot strica datele.
- **O copie făcută de mână** păstrează pornite transmiterea automată e-Factura, legătura cu ANAF și mesajele către alte programe,
  și poate transmite la prima ei pornire. Opriți-le înainte de copiere. O arhivă restaurată, una importată și o societate
  reparată pornesc cu transmiterea oprită.
- **O versiune nouă** aduce la zi datele mai vechi când se deschid, după o arhivă a lor. Un program mai vechi nu deschide datele
  unuia mai nou.
- **Parola ADMIN uitată.** Închideți programul și rulați `libreconta-server --data <dosar> --parola-noua`. Se cere una nouă, iar
  pasul al doilea al lui ADMIN se oprește. Cine poate face asta poate citi și dosarul, deci protejați contul de Windows al
  calculatorului.
- **Un singur program odată** folosește un dosar. A doua pornire aduce în față fereastra deschisă.

## Ce pleacă de pe calculator

Nimic, până când nu o cere cineva. Serviciile din listă le pornește un administrator, în afară de cursurile valutare.

| Serviciu | Ce se trimite |
|---|---|
| SPV al ANAF (e-Factura, e-Transport) | facturi și notificări de transport; la alegere, facturile noi pleacă singure |
| Registrul plătitorilor de TVA al ANAF | codurile fiscale ale terților și o dată |
| VIES al Comisiei Europene | codurile de TVA ale terților din Uniune și al dumneavoastră |
| REGES-ONLINE | contractele salariaților și modificările lor |
| Serverul dumneavoastră SMTP | mesajele trimise de un utilizator și raportul zilnic e-Factura |
| Magazinul dumneavoastră (WooCommerce, PrestaShop, eMAG, MerchantPro) sau o adresă pentru fișierul de stoc | codurile, cantitățile și prețurile articolelor; comenzile vin înapoi |
| euPlătesc, Netopia | numărul, suma și clientul unei facturi, pentru linkul ei de plată |
| DPD | cererea listei de borderouri |
| BNR sau Banca Centrală Europeană | numai cererea cursurilor |
| ANAF, din „Declarații ANAF” | declarațiile pe care le depuneți, după un da; pentru stare și recipisă, ID-ul și codul fiscal; pentru mesajele SPV, codul fiscal |
| ANAF, pentru formulare și DUKIntegrator, și GitHub, pentru Java (Eclipse Temurin) | numai cererea fișierelor; declarațiile nu pleacă |
| SAGA WEB, la o preluare cu cheia de acces | cheia, codul fiscal al societății și perioada cerută; nimic din contabilitate |
| Let's Encrypt | numele serverului și, dacă îl scrieți, un e-mail |
| Adresele puse de un Admin pentru mesaje | ce s-a întâmplat: documente, plăți, răspunsuri ANAF, închideri de lună |
| Un asistent AI legat de un Admin | ce citește el; ajunge la firma care îl face |

Parolele și cheile acestor servicii stau în fișiere din dosarul de date pe care le poate citi numai contul programului. Nu sunt
în contabilitate, în copiile sau în arhivele ei, iar programul nu le mai arată.

Un utilizator trimite mesaje numai cu dreptul „Poate trimite e-mail”. Pleacă cel mult 500 de mesaje în masă pe utilizator și
oră, numai către terți cu facturi neachitate. Ieșirile importate din fișierul altui program rămân în afara transmiterii automate
e-Factura, dacă nu le include un administrator.

Programul nu caută versiuni noi. Urmăriți locul de unde îl aveți.

## Limite

**Încă nedovedit**

- Niciun contabil nu a verificat programul.
- Programul a fost încercat pe Windows numai sub Wine 12: acolo fereastra se deschide, își primește mesajele, salvează fișiere și
  se închide, dar Wine nu arată ce desenează WebView2. Pe un Windows adevărat s-au văzut numai câteva ecrane.
- Programul pentru macOS este construit pe Linux. Nimeni nu l-a pornit încă pe un Mac.
- Părțile care vorbesc cu alte servicii au rulat numai cu înlocuitori, niciodată cu cele reale.
- Nimic nu a fost încercat la ANAF cu un certificat real.
- Let's Encrypt a fost încercat cu o autoritate de probă pe calculatorul nostru, nu cu un domeniu real.
- Serverul MCP a fost încercat cu bibliotecile oficiale de client, nu cu Claude sau Codex.
- Legătura cu SAGA C a fost încercată numai pe baze de test. Nimeni nu a restaurat încă în SAGA C o arhivă făcută de
  LibreConta: [docs/punte-saga.md](docs/punte-saga.md#limite).
- Preluarea din SAGA WEB nu a fost încercată cu serviciul real și nici cu o arhivă de acolo, ci cu un înlocuitor făcut după
  documentația lui publică: [docs/saga-web.md](docs/saga-web.md).
- Fișierele fiscale din teste, inclusiv SAF-T și situațiile financiare, trec de validatoarele ANAF, rulate fără internet. Un
  fișier valid nu dovedește că sumele sunt corecte.
- Fișierele de bancă, rapoartele platformelor și bonurile pentru casele de marcat urmează descrierile publice ale formatelor.
  Niciunul nu a fost încercat la o bancă, cu un cont de platformă sau cu un aparat.
- Preluarea din SAGA C a fost încercată pe 15 baze de date de test din versiunea 3.0.607, pe una mare făcută din ele (174.116
  articole contabile, 25.518 documente) și pe 4.683 de copii cu câte o valoare ciudată. Nu a fost încercată nicio bază a unei
  firme reale și nicio altă versiune. Niciuna nu avea comenzi cu producție variabilă, așa că preluarea lor a fost încercată numai
  pe date inventate.

**Ce nu merge**

- Formatele fără descriere publică: programele de case de marcat KFprint (Datecs, Activa), FprWin și ServerTremol (Activa, Tremol)
  și QFiscal (Samsung), fișierele PDF ale Uber, Bolt și Lime, fișierele Bolt Food, BlackCab, Bringo, Yango, Tazz și Doraly,
  serviciul Libra Bank, fișierul RVS din Revisal și codul de bare al unui ordin de plată. Un exemplu de astfel de fișier este de
  ajuns ca să fie adăugat.
- Declarația 700 cuprinde modificările ținute în program (perioada de TVA, înregistrarea, anularea, TVA la încasare, impozitul pe
  profit sau pe venit), nu și celelalte secțiuni ale formularului.
- LibreConta nu are o aplicație comună la ANAF și niciun server al lui la mijloc. Fiecare birou își face aplicația.
- Legătura cu SAGA C nu merge în același timp cu SAGA C deschis și nu scrie în altă versiune decât 3.0.607.
- Un telefon este prea mic pentru ecrane. Este nevoie de o fereastră de cel puțin 1024 x 700.

## Rulare din sursă

Aveți nevoie de [Rust](https://rustup.rs) și de un compilator C, pentru SQLite. `rust-toolchain.toml` numește versiunea de Rust, iar
`rustup` o aduce singur. Programul se construiește și se testează pe Linux; tot acolo se construiesc și versiunile de Windows și de
macOS ([installer/README.md](installer/README.md)). O construire pe macOS sau direct pe Windows nu a fost încercată.

    cargo run --release -- --data ./data

La prima pornire programul scrie o adresă cu un cod, `http://127.0.0.1:7340/#cod=…`. Deschideți-o și alegeți parola utilizatorului
ADMIN. După aceea ajunge http://127.0.0.1:7340.

Acesta este `libreconta-server`, programul pentru consolă. Fereastra de Windows este `LibreConta.exe`
(`cargo run --release --bin LibreConta`). Pe Linux aceeași comandă deschide ecranele într-o fereastră fără bare, făcută de Chrome sau
Edge.

| Opțiune | Ce face |
|---|---|
| `--data <dosar>` | dosarul cu societățile; `data` dacă lipsește |
| `--port <port>` | portul de pe acest calculator; 7340 dacă lipsește |
| `--open` | deschide ecranele și în browser |
| `--window` | le deschide într-o fereastră fără bare, făcută de Edge sau Chrome; programul se oprește cu ea |
| `--parola-noua` | cere o parolă nouă pentru ADMIN și se oprește |
| `--serviciu` | pornește de acum odată cu calculatorul; cere un administrator al calculatorului |
| `--fara-serviciu` | nu mai pornește odată cu calculatorul |
| `--mcp` | leagă un asistent AI de programul pornit |
| `--help` | scrie opțiunile |

| Variabilă | Ce face |
|---|---|
| `LIBRECONTA_SETUP_CODE` | codul primei porniri, de cel puțin 12 caractere, pentru o instalare fără consolă |
| `LIBRECONTA_BROWSER` | browserul folosit de `--window` |
| `LIBRECONTA_KEY` | cheia asistentului, pentru `--mcp` |
| `LIBRECONTA_URL` | adresa programului pornit, pentru `--mcp` |

## Construirea instalatorului de Windows

Se construiește pe Linux, cu Docker. O singură dată, pentru țintă și imagine:

    rustup target add x86_64-pc-windows-gnu
    docker build -t libreconta-windows installer/windows

Apoi, la fiecare construire:

    installer/windows/run.sh installer/windows/build.sh

Instalatorul, arhiva cu codul sursă și sumele lor de control sunt apoi în `target/windows`. Același container rulează testele
programului de Windows sub Wine:

    installer/windows/run.sh cargo test --workspace --target x86_64-pc-windows-gnu

## Cum este așezat codul

Codul, comentariile și mesajele din git sunt în engleză; ecranele și documentele sunt în română.

| Dosar | Ce este în el |
|---|---|
| `crates/core` | regulile contabilității: articole, stocuri, salarii, declarații, preluare; fără rețea și fără ecrane |
| `crates/core/data` | tabelele din lege: cote, salarii minime, planuri de conturi, coduri |
| `crates/core/src/schema` | tabelele unei societăți și pașii care aduc la zi datele mai vechi |
| `crates/server` | programul: adrese, drepturi, servicii de pe internet, fereastra de Windows |
| `crates/server/ui` | ecranele: module JavaScript simple și o singură foaie de stil, fără pas de construire |
| `e2e` | testul din browser |
| `verify` | ce trebuie să fie adevărat mereu, cu verificarea fiecărei proprietăți și dovada că verificarea poate pica |
| `installer` | cum se fac [versiunile](installer/README.md): instalatorul de Windows, arhivele de Linux și de macOS |
| `docs/noutati` | ce este nou în fiecare versiune |
| `docs` | lista de funcții, ce s-a observat, planul de conturi, imagini, ghidurile pentru [server](docs/server.md), [API](docs/api.md), [legătura](docs/punte-saga.md) și [SAGA WEB](docs/saga-web.md) |

Nucleul nu știe nimic despre server. Serverul este făcut cu [axum](https://github.com/tokio-rs/axum) și răspunde ecranelor cu JSON.
Datele sunt SQLite, compilat în program. Fereastra folosește [wry și tao](https://github.com/tauri-apps/wry). Banii se numără în
bani întregi, niciodată cu virgulă mobilă.

## Teste

    cargo test --workspace
    cargo clippy --workspace --all-targets

Sunt aproape 1.500 de teste. `verify/check.sh core` (sau `stock`, `recorded`, `rights`, `browser`, `theme`) rulează un grup, cu
programele lui de test în paralel, ceea ce merge mai repede.

**Sesiuni înregistrate.** `crates/core/tests/*_replica.rs` repetă sesiuni reale din programul de referință și compară soldurile,
articolele contabile, jurnalele de TVA, decontul 300, sumele neachitate, adaosul, stocurile și salariile cu ce a dat acela.

**Testul din browser.** Are nevoie de Node.js, de un Chromium și de programul pornit pe un dosar de date gol. Într-un terminal:

    LIBRECONTA_SETUP_CODE=cod-pentru-test cargo run -- --data /tmp/date-de-test

În altul:

    cd e2e && npm ci && npx playwright-core install chromium && cd ..
    LIBRECONTA_URL=http://127.0.0.1:7340 node e2e/ui.mjs

`PARTS=sales,theme` rulează numai aceste părți din cele 56, iar `SHOTS=<dosar>` salvează imagini.

Partea `saga-web` rulează numai dacă și programul, și testul sunt pornite cu `LIBRECONTA_SAGA_WEB_PROBA=http://127.0.0.1:7341`.
Acolo testul își deschide înlocuitorul lui SAGA WEB. Programul trebuie să fie cel de probă (`cargo run`), pentru că numai el
ascultă de adresa aceasta.

**Proprietăți.** `verify/ledger.tsv` are 28 de afirmații care trebuie să fie adevărate mereu, de exemplu „după o preluare, fiecare cont
are același sold ca în datele vechi”, fiecare cu codul pe care îl acoperă.

**Preluarea.** `saga_sample.rs` o încearcă pe o societate mică, făcută de noi. Testele din `saga_takeover.rs` au nevoie de baze de
date SAGA C, care nu sunt în acest depozit, așa că sunt sărite. Cu un dosar care are câte un dosar pentru fiecare moment, fiecare cu
`config.fdb` și `0001.fdb`:

    SAGA_DB_DIR=<dosar> cargo test -p libreconta-core --test saga_takeover -- --include-ignored

**Fișiere fiscale.** Cu `FISCAL_XML_DIR=<dosar>` testele își scriu fișierele fiscale și acolo, ca să le poată verifica validatoarele
ANAF. Validatoarele nu fac parte din acest depozit. Verificarea schemei SAF-T are nevoie de `xmllint`; fără el testul o spune și merge
mai departe. `SEEDS=<număr>` lungește testele aleatoare de stocuri și de TVA.

## Cum puteți ajuta

Ce ajută acum cel mai mult nu este cod:

- un contabil care lucrează în el o lună, alături de alt program, și spune ce este greșit;
- o încercare pe un Windows 10 sau 11 adevărat;
- o conectare la ANAF cu un certificat real, și ce s-a văzut la fiecare pas;
- cine are o licență SAGA C: restaurarea unei arhive făcute de LibreConta;
- cine lucrează în SAGA WEB: o preluare cu o arhivă de acolo și una cu cheia de acces;
- exemple de fișiere din „Ce nu merge”, fără nume și sume reale.

Pentru cod sunt câteva reguli, iar cele mai multe au teste:

- `unsafe` este interzis, iar avertizările clippy sunt erori.
- Datele făcute cu o versiune dată trebuie să se deschidă mereu. Fișierele din `crates/core/src/schema` ale unei versiuni lansate nu
  se mai schimbă; o modificare a tabelelor este un pas nou în `crates/core/src/versions.rs`.
- Cifrele înregistrate din `crates/core/tests/data/reference-*` nu se modifică niciodată ca să treacă un test.
- O adresă nouă a serverului are nevoie de drepturile ei în `crates/server/src/api/access.rs` și de o linie în `security_tests.rs`.
- Un fișier nou din `crates/server/ui` se adaugă în lista din `crates/server/src/api.rs`.
- O funcție făcută, sau care diferă intenționat, se scrie în `docs/parity/parity.csv` sau în `docs/observations.md`.

## De unde se știe cum trebuie să lucreze

Surse: manualul public de utilizare, legea, fișierele publicate de ANAF, și rularea programului de referință cu urmărirea a ceea ce
face. Limita este Legea 8/1996 privind dreptul de autor:

- Articolul 78 alin. (2) permite utilizatorului legitim să analizeze, să studieze și să testeze un program în timp ce îl instalează,
  îl afișează și îl rulează.
- Articolele 79 și 80 permit traducerea codului lui (decompilare, dezasamblare) numai pentru interoperabilitate, iar rezultatele nu se
  pot folosi pentru altceva. De aceea nimeni nu îl decompilează și nu îl dezasamblează pentru acest proiect.

Preluarea citește tabelele cu datele utilizatorului din fișierul Firebird 3, a cărui structură este publică, odată cu sursa Firebird.
Nu citește procedurile și triggerele aflate în același fișier și nu are nevoie de nicio parolă.

Meniurile, câmpurile, ordinea lor și tastele se numesc și stau ca în programul de referință, ca utilizatorii lui să le recunoască.
Desenele, imaginile și machetele de rapoarte sunt făcute pentru acest program, iar manualul programului de referință nu se află în
acest depozit.

## Licență

LibreConta este software liber, sub GNU Affero General Public License, versiunea 3 sau ulterioară. Textul întreg este în
[LICENSE](LICENSE). Vine fără nicio garanție. Dacă dați programul mai departe, sau lăsați pe alții să folosească prin rețea o versiune
modificată, dați-le și codul ei sursă.

Conține literele [Selawik](https://github.com/microsoft/Selawik) (SIL Open Font License 1.1,
[textul](crates/server/ui/fonts/LICENSE.txt)). Versiunea de Windows are și `WebView2Loader.dll` de la Microsoft
([licența](installer/windows/WebView2-LICENSE.txt)), iar instalatorul pune licențele tuturor bibliotecilor lângă program, în
`LICENTE-BIBLIOTECI.txt`.
