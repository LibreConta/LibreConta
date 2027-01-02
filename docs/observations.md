# Observații despre programul de referință

Programul de referință este SAGA C 3.0.607, cu instalatorul oficial semnat de SAGA Software S.R.L. la 24 decembrie 2026,
SHA-256 `6a52e7eb3b0d06848a46bb90417c86b0650aa9b246e0a7d5d6202470c92ed977`. A rulat între 26 și 28 decembrie
2026 sub Wine 10, cu .NET Framework 4.8 și Firebird 3.0, fără legătură la rețea. Metoda: folosire obișnuită a
programului, capturi de ecran și exportul lui CSV. Nimic nu a fost decompilat.

„La fel” înseamnă că LibreConta face acum același lucru.

## Societăți

| Ce s-a văzut | LibreConta |
|---|---|
| Fără nicio societate, la pornire se deschide ecranul societăților; primul cod este 0001 | la fel |
| Codul fiscal primește numai cifre. O cifră de control greșită ridică o întrebare, cu „Nu” ales dinainte | la fel, dar butonul ales dinainte îl decide browserul |
| Fiecare dintre cele două conturi bancare are cont, bancă și sucursală | la fel |
| Implicit: societate comercială, TVA lunar, fără TVA la încasare, FIFO, închidere lunară a cheltuielilor și veniturilor | la fel pentru ce este făcut |
| Conturi implicite: casa 5311 și 5314, banca 5121 și 5124, decontări 542 și 581 | la fel, într-o singură listă |
| Alte conturi implicite: 401, 404, 462, 403, 4111, 461, 413, 371, 635, 691, 698, 6231, 6582, 121 | la fel, în „Conturi automate” |
| După autentificare, listele pornesc de la prima zi a celei de-a patra luni dinaintea datei de lucru, fără sfârșit (01.08.2026 - 31.12.9999 la 28.12.2026) | la fel; o contabilitate rămasă mai în urmă pornește cu luna la care a ajuns |

## Solduri inițiale

| Ce s-a văzut | LibreConta |
|---|---|
| Când începutul este în ianuarie, sumele precedente se copiază din soldurile inițiale | la fel |
| Totalurile se schimbă pe loc; există coloane de sold debitor și creditor | la fel |
| Totalurile inegale sunt refuzate | la fel |
| Sumele pe 5121 și pe 5121.1 sunt acceptate amândouă și se adună | la fel |
| Validarea se poate anula | la fel, cât timp nu este înregistrat nimic |
| Soldurile se înregistrează la 31 decembrie, în contrapartidă cu 891 | apar ca articole contabile, dar nu se păstrează în jurnal |

## Planul de conturi

| Ce s-a văzut | LibreConta |
|---|---|
| 583 de conturi | vezi `chart-of-accounts.md` |
| `51211` este refuzat; `442.1` este acceptat | la fel |
| Un analitic nou ia tipul contului de care ține | la fel |

## Articole contabile

| Ce s-a văzut | LibreConta |
|---|---|
| Data este cea de azi. Explicația este denumirea contului debitor, sau a celui creditor când debitul este `%` | la fel |
| 14 tipuri: Diverse, Intrari, Iesiri, Amortizare, Casa, Banca, Deconturi, Casa - valuta, Banca - valuta, Salarii, Inchidere, Preluare, Export, Import | la fel |
| Un articol compus cu totalul greșit este refuzat; „Egalizare” îl corectează | la fel |
| Fiecare linie a unui articol compus are explicația ei; are una și linia cu `%` | la fel |
| Conturile de casă, bancă și decontări sunt refuzate într-un articol compus | la fel |
| Sumele zero și cele negative sunt acceptate | la fel |
| O înregistrare directă pe un cont de TVA ridică o întrebare | la fel |
| Sumele se arată ca `1 210.00` | la fel |
| Numai punctul este separator zecimal; virgula este ignorată | merge și virgula, pentru că o virgulă ignorată face din 1500,50 suma 150050 |

## Situații

| Ce s-a văzut | LibreConta |
|---|---|
| Balanța de verificare are șapte perechi de coloane, cu bife, și o coloană cu tipul | la fel |
| Balanța într-o valută: aceleași coloane; suma în valută a unui articol contabil se pune pe amândouă conturile lui, așa că apar și mărfurile (371 100.00, 401 60.00 și 100.00, 5124 60.00 EUR) | la fel |
| Balanța pe activități: contul întreg, iar sub el `628 (001)` cu numele activității și partea ei. Se împart și articolele care închid cheltuielile și veniturile | la fel |
| Fișa contului: o singură coloană de sold, cu D sau C; sume precedente, rulaj și sume totale | la fel |
| Cartea Mare: câte un cont, cu debitul și creditul pe conturi corespondente | la fel; un tabel cu toate conturile este a doua vedere |
| Registrul jurnal: o coloană „Auto” (X: făcut de un document sau de un pas, I: închiderea TVA, a impozitului pe profit, a cheltuielilor și veniturilor) și opțiuni de tipărire | la fel |
| Fiecare situație are perioada ei, separat de intervalul listelor. Pornește pe luna curentă la fiecare deschidere | la fel; o preferință o pornește pe interval |
| Lângă date: o listă de luni, una de ani și două săgeți, în sus pentru luna dinainte, în jos pentru cea următoare. Când cele două date nu sunt o lună întreagă, lista de luni este goală | la fel |
| Fișa contului cerută dintr-un document se deschide pe luna acelui document; cerută dintr-o situație, pe perioada situației | la fel |
| „Fișe conturi” arată sus lista conturilor; săgețile trec prin ele, iar fișa le urmează | la fel |
| „Balanțe” întreabă întâi ce serii, ce perioadă și ce conturi cu analitice, și propune din nou ultimele răspunsuri | la fel |
| Primește 3 până la 5 serii și refuză mai multe | primește 1 până la 7 |
| Balanța arată, cu zerouri, și un cont ale cărui înregistrări se anulează între ele | la fel |
| Situația terților: „Toate intrările - lei” pune facturile în valută la valoarea în lei, cu reevaluările de la sfârșit de lună; „Lei” și fiecare valută stau separat | la fel |

## Închiderea lunii

| Ce s-a văzut | LibreConta |
|---|---|
| Pași: stocuri, TVA, amortizare, cheltuieli și venituri. Fiecare are butoane de validare, de afișare a notelor contabile (N.C.) și de anulare | la fel |
| Luna se închide numai după TVA, stocuri, și cheltuieli și venituri | la fel |
| TVA: `4427=4426 210` și `4427=4423 105`, în ultima zi a lunii, fără număr de document | la fel |
| Rezultat: `121=%` cu soldurile debitoare și `%=121` cu cele creditoare, și când este o singură linie | la fel |
| TVA se poate anula cât timp închiderea cheltuielilor și veniturilor rămâne validă. Întâi trebuie anulată luna | la fel |
| Cheltuieli și venituri fără amortizare: o întrebare. Luna însăși este refuzată apoi, până când se înregistrează amortizarea | la fel |
| Cheltuieli și venituri la sfârșitul unui trimestru, fără impozit: o întrebare; „Nu” duce la impozit | la fel |
| Pasul stocurilor numește documentele lunii care nu sunt validate și întreabă | la fel |
| Fiecare întrebare se pune separat; un „Da” nu răspunde niciodată la următoarea | la fel |
| Decembrie se închide fără nicio întrebare. În ianuarie 121 rămâne deschis; sumele precedente sunt soldurile de la 31 decembrie | la fel |
| Cheltuielile și veniturile în avans sunt un pas separat: `613=471` „Ch. in avans nr. A1 …”, fără număr de document. Prima lună se pune întreagă. Suma este ce a rămas, împărțit la lunile rămase, tăiat la bani: 1 000 lei în 12 luni sunt 8 × 83.33 și 4 × 83.34 | la fel |
| **O înregistrare pe 628 adăugată după închiderea cheltuielilor și veniturilor a fost acceptată, iar luna s-a închis cu 628 încă deschis, fără nicio avertizare** | întreabă întâi; se poate merge totuși mai departe |

## Comercial

| Ce s-a văzut | LibreConta |
|---|---|
| Furnizorii și clienții au coduri de la 00001 și conturile 401.00001 și 4111.00001, create cu denumirea terțului | la fel |
| Un cod fiscal greșit ridică o întrebare la salvare | la fel |
| 21 de tipuri de articole, cu conturi și marcaje fixe; articolele au coduri de opt cifre, gestiunile de patru | la fel |
| Intrare: câte un articol contabil pe cont, apoi TVA pe fiecare cotă. N50 trece jumătate din TVA pe contul liniei | la fel |
| Tipul T: `4426=4427`, de plată este numai valoarea netă. Tipul A: 408 și 4428, nimic de plată | la fel |
| Tipurile P și I (pro-rata) se înregistrează ca o factură. La închiderea TVA nu urmează implicit nicio ajustare | la fel |
| TVA la încasare: 4428.TP, apoi `4426=4428.TP` pentru partea plătită, cu tipul „TVA - plata” | la fel |
| Fereastra de plată: data de azi la intrări, data documentului la ieșiri; ultimul cont folosit pentru terț | la fel |
| Devalidarea unui document plătit pune două întrebări: continui, și șterg plățile („Nu” este ales dinainte) | la fel |
| Stornarea unei ieșiri: numărul următor, data de azi, cantități negative | la fel |
| Jurnal de bancă: un rând pe zi, cu soldul de început și de sfârșit; soldul inițial este o zi separată | la fel |
| Jurnale de TVA cu referințe numerotate; o intrare cu taxare inversă apare și în jurnalul de vânzări | la fel |
| Decontul 300: la TVA la încasare intră numai partea plătită; lei întregi | la fel; totalurile adună rândurile rotunjite, pentru că ANAF le verifică |
| O societate neplătitoare de TVA primește 0% pe liniile noi. Un 21% scris de mână se înregistrează pe 4426 fără niciun mesaj | la fel, cu o avertizare |
| Balanța analitică: rândul sintetic cu totalul lui, apoi rândurile analitice | la fel |
| Registrul inventar: pe an, valoarea contabilă lângă cea inventariată, cu diferențe și cauze | la fel |
| Un număr de ieșire deja folosit ridică o întrebare cu data celeilalte ieșiri | la fel |
| Bonurile (B și C) se numerotează separat de facturi; avizul nu primește număr | la fel |
| Numărul propus se uită numai la ieșirile din intervalul afișat | cel mai mare număr al tuturor ieșirilor, vezi mai jos |
| Un document fără linii se poate valida | la fel, cu o avertizare |
| Contract de 1 000 lei cu avans de 300 și trei rate: 300.00, apoi câte 233.33; facturile se validează imediat | la fel; ultima rată ia restul (233.34) |
| Ieșirile de tip T, S, d și n pornesc cu TVA 0%; A se înregistrează pe 418 și 4428; B, C, f, e, U și H ca o factură | la fel |
| Jurnalul de vânzări: B, C, f, e, U și H la cele taxabile, T, S și d la „alte scutite”, A și n nicăieri. Decontul 300: T pe rândul 13, S și d pe rândul 14 | la fel |
| O intrare cu numărul, furnizorul și data alteia ridică o întrebare; la fel o ieșire cu un număr folosit | la fel |
| Un total sau o valoare scrisă de mână dă înapoi prețul unitar; un TVA scris peste cel calculat păstrează totalul și mută valoarea (100.01 + 20.99) | la fel |
| `+` și `*` în cantitate o calculează (2*3, 2+3+1) | la fel, fără banda de deasupra câmpului |
| Un furnizor al cărui cont este 5311 se plătește pe loc: `628=5311`, `4426=5311`, iar liniile apar în registrul de casă | la fel |

## Avize, discounturi și retururi

| Ce s-a văzut | LibreConta |
|---|---|
| „Asociere aviz” apare numai când intervalul are un aviz validat al terțului; arată liniile încă nefacturate | la fel |
| Factura de transport se scrie în interiorul intrării. Valoarea ei se împarte pe linii după valoare și merge direct pe contul de stoc: `371=401 250.00` și `371=401 30.00` „Intrare asoc. …” | la fel |
| Factură de intrare după aviz: `371=408 -100`, `4428=408 -21`, apoi `371=401 100` și `4426=401 21` | la fel |
| Ieșire după aviz: `418=707 -60` „Aviz …”, `418=4428 -12.60` „TVA aviz 21 …”, apoi articolele unei facturi; linia avizului nu se poate modifica | aceleași articole; linia se poate modifica |
| Discount financiar: o linie separată pe 767, înregistrată `401=767 10.00`, cu TVA -2.10 ca articol separat | la fel |
| Marfa returnată de un client intră la costul zilei, nu la cel de la prima vânzare | la fel |

## Valută

| Ce s-a văzut | LibreConta |
|---|---|
| Un furnizor din UE pune singur tipul T; suma neachitată rămâne în valută | la fel |
| Intrările în valută își numerotează NIR-urile separat de cele în lei | la fel |
| Plată sau încasare la alt curs: terțul iese la cursul facturii, iar diferența corectează contul de bancă, `6651=5124` sau `5124=7651` „Dif. curs …” | la fel |
| Import din afara UE: `371=401`, apoi taxa vamală, comisionul vamal și accizele ca `371=446`, și `4426=462` pentru TVA la toate. În jurnalul de TVA la 2-3, în decontul 300 pe rândul 24 | la fel |
| Sfârșit de lună: „Reevaluare EUR - <denumire>” pentru ce este încă deschis | la fel |
| Jurnalul de TVA: coloanele 11-12 pentru bunuri din UE; decontul 300 rândurile 5, 5.1, 20 și 20.1 | la fel |

## Stocuri

| Ce s-a văzut | LibreConta |
|---|---|
| Un transfer între gestiuni cu același cont înregistrează `371=371` „Transfer articole (<cod>)” | la fel |
| FIFO: 15 bucăți din 10 la 10.00 și 10 la 12.00 costă 160.00; adaosul apare pe ieșire | la fel |
| Costul se înregistrează la pasul stocurilor din închiderea lunii, `607=371`, cu data și numărul ieșirii | la fel |
| Gestiune la preț de vânzare: `371=%` cu 4428 și 378 la intrare; pasul stocurilor scoate adaosul, TVA și costul în trei articole. Salvarea unei astfel de gestiuni pune patru întrebări | la fel, cu o singură întrebare |
| Schimbare de preț: `371=378` și `371=4428` la pasul stocurilor; apare în meniu numai când există o astfel de gestiune | la fel |
| Producție: linii din rețetă, `601=301` „Cons. PRODUS (cod)” și `345=711` „Prod. PRODUS (cod)”; salvarea fără preț ridică o întrebare | la fel |
| O producție cu preț prestabilit scris de mână intră la acel preț; diferența față de consum nu se înregistrează | la fel |
| Bon de consum: pasul stocurilor înregistrează `601=301` „Bon consum - <explicație>”; mărfurile nu se pot consuma | la fel |
| Inventariere: plus `371=607` și minus `601=301`, fiecare „Diferente la inventar”, la data inventarierii | la fel |
| Obiecte de inventar date în folosință: pasul stocurilor înregistrează `603=303` „Dare in fol. - <explicație>” și `8035=999` „Dare in folosinta <denumire>” | la fel |
| Obiecte de inventar casate: `999=8035` „Casare <denumire>”, înregistrat la validare | același articol, înregistrat la pasul stocurilor |
| Gestiune global-valorică: intrare `371.4=%` cu 4428.4 și 378.4; descărcarea înregistrează `607.4`, `378.4` și `4428.4` în contrapartidă cu `371.4`, cu un K de șase zecimale | la fel |
| O vânzare peste stoc arată un raport, dar ieșirea se validează; bucățile lipsă iau ultimul preț | la fel |
| Metoda de stoc se poate schimba oricând. Costul mediu este unul mobil, ținut pe fiecare gestiune | la fel; lunile cu pasul stocurilor înregistrat își păstrează costurile |
| Un articol urmărit pe loturi: un lot nou pe o linie de intrare ridică o întrebare, apoi apare fereastra „Loturi” (cod, expirare, zile de alertă, explicație, data fabricației). „Validez” o deschide pentru o linie de intrare fără lot | la fel |
| „DESCARCARE MANUALA” se deschide la „Validez” pentru fiecare linie care ia astfel de bucăți, la ieșiri și transferuri: un rând pentru fiecare intrare, și pentru cele de dinaintea loturilor. 2 bucăți la 10 fără lot, 5 din lotul A la 10 și 3 din lotul B la 12 costă 106.00. „FIFO” împarte după dată și acceptă pe loc | la fel, și completată dinainte |
| Factura tipărește sub articol câte un rând pentru fiecare lot: cod, bucăți, expirare, data fabricației, apoi explicația | la fel |
| Un lot din stoc ridică o alertă de la zilele lui de alertă încolo | la fel |
| Situația stocurilor pe loturi are bucățile inițiale, intrate, ieșite și finale ale fiecărui lot, la prețul lotului | la fel |
| „Cod PLU” al unui articol este un număr întreg, 0 pentru niciunul. Niciun meniu și niciun buton al articolelor nu face un fișier pentru cântare | la fel |

## Salarii

| Ce s-a văzut | LibreConta |
|---|---|
| Lei întregi; CAS 25%, CASS 10%, impozit 10%, CAM 2.25%, fiecare rotunjit separat | la fel |
| Deducerea personală folosește salariul minim în vigoare în luna statului | la fel, dintr-un tabel cu date și surse |
| „Actualizare date” adaugă singur cei 300 de lei netaxabili unui salariat cu normă întreagă la salariul minim | la fel; se pot scoate de pe linie |
| Cu 3 zile neplătite din 20, suma netaxabilă este 255 (300 x 136/160); dispare când brutul trece de 4 300 | la fel, pentru amândouă sumele din lege |
| Ore suplimentare și de noapte: procentul este toată plata orei (10 ore la 75% din 4 050 lei pentru 160 de ore dau 190) | la fel, și fiecare linie poate avea procentul ei |
| 5 zile de concediu de odihnă: timp lucrat 3 038, concediu 1 013, total 4 051 | la fel |
| Colaboratorii, administratorii și „Alte categorii” se plătesc ca salariații, dar se înregistrează separat: `621=401`, `401=%` cu 444, 4315 și 4316, `6462=436`; fără CAM pentru un colaborator (`assimilated_replica.rs`) | la fel |
| Autorii, arendatorii și asociații primesc „Salariu brut” în fiecare lună | la fel; o înregistrare în registru îl înlocuiește |
| Sporuri permanente: un procent se plătește pentru timpul lucrat și concediul de odihnă, o sumă fixă nu se micșorează niciodată, iar plata concediului stă fără ele (`bonus_replica.rs`) | la fel |
| „Retineri”: alegerea „Retinut din” hotărăște ce micșorează. Din salariul pe timpul lucrat sau din cel total micșorează brutul, cu CAS și CASS; din baza de impozit numai impozitul; din salariul net numai ce se plătește | la fel |
| „Simulare calcul salariu”: de la brut la net și înapoi, cu contribuții, deducere și costul angajatorului | la fel |
| Marcajul „Pensionar” singur nu schimbă nimic; „Baza contributii egala cu salariul” ridică baza minimă a unui salariat cu timp parțial | la fel; validarea avertizează la un astfel de pensionar |
| Salariat cu timp parțial: CAS și CASS se completează până la cele pentru 3.750 lei (februarie 2026), pe `6458=4315` și `6458=4316` | la fel |
| Concediu medical de 5 zile la 55%: prima zi nu se plătește; indemnizația suportată de angajator intră în `641=421` | la fel |
| Un concediu medical dinainte intră în baza celui de după, cu zilele și indemnizația lui: 15 zile și 3 038 lei cu 5 zile și 446 lei sunt 20 de zile, 3 484 lei, 174.20 pe zi | la fel (OUG 158/2005 art. 8 (2) a) și 10 (4) a)) |
| Articole în ultima zi a lunii: `641=421`, `421=%` cu 444, 4315 și 4316, `6461=436` | la fel |
| Plata salariilor: câte un rând pentru fiecare datorie, documentul `PS1 2/2026` | la fel |
| Tichete de masă: în bazele de CASS și de impozit, nu în cea de CAS; intră la deducere; `6422=5328`, celelalte tichete și avantaje `6421=5328`; netul le lasă deoparte | la fel |
| Arendă 1 000 lei: 20% cheltuieli, impozit 80. Drepturi de autor: 40% cheltuieli, impozit 60. Zilier: CAS 250, impozit 75. Un singur articol pentru toți: `621=401`, apoi `401=%` cu 4315 și 444, în statul lunii | la fel |

## Imobilizări

| Ce s-a văzut | LibreConta |
|---|---|
| Codul de clasificare este obligatoriu; pune durata legală cea mai scurtă și cele trei conturi | la fel; s-au văzut numai conturile clasei 2.2.9. |
| Amortizarea începe în luna de după intrare: `6811=2813`, „Amort. <denumire>” | la fel |
| Accelerată: jumătate din valoare în primele 12 luni, restul în părți egale | la fel |
| Casarea și vânzarea pun și amortizarea acelei luni: `2813=2132 750`, `6583=2132 5 250` | la fel |
| Reevaluarea valorii brute: valoarea scrisă este noua valoare brută, iar amortizarea crește în aceeași proporție | la fel |
| Reevaluarea valorii nete: amortizarea ajunge la zero, diferența merge în 105 sau pe cheltuială | la fel |
| O modernizare are nevoie de numărul unei intrări care există | la fel |

## Impozite

| Ce s-a văzut | LibreConta |
|---|---|
| Impozitul pe profit este o pagină a închiderii de lună, deschisă în ultima lună a trimestrului; calculul pornește de la 1 ianuarie | la fel |
| Limite: protocol 2% din profitul contabil la care se adaugă protocolul și impozitul înregistrat; sponsorizare 0.75% din cifra de afaceri, cel mult 20% din impozit, propusă singură | la fel |
| O pierdere din anii trecuți se ia cum a fost scrisă, până la tot profitul | cel mult 70% din profit, cum spune art. 31; pierderea unui an se propune în anul următor |
| Cifra de afaceri din ecranul de închidere se arată în euro la cursul BNR din 31 decembrie al anului dinainte | la fel |
| `691=4411` în lei întregi, în ultima zi a trimestrului; formularul 100 îl preia cu codul 103 | la fel |
| Trimestrele 1-3 nu înregistrează niciodată un impozit negativ; decembrie ia înapoi ce s-a înregistrat în plus | la fel |

## e-Factura

| Ce s-a văzut | LibreConta |
|---|---|
| Pagini pentru generare și transmitere, răspunsuri, importul facturilor emise și primite, și configurare | la fel; neconectat la SPV |
| Fără conexiune, programul spune că nu se transmite nimic și nu vin răspunsuri | la fel |

## Cifre

Toate cifrele a trei balanțe de verificare (ianuarie înainte de închidere, ianuarie închisă, februarie) sunt egale.
Testul este `crates/core/tests/replica.rs`: 35 de rânduri de conturi cu câte 14 sume, plus tipurile conturilor.
Sesiunea comercială este în `trade_replica.rs`: 23 de articole, amândouă jurnalele de TVA, decontul 300, sumele
neachitate și balanța analitică. `vat_replica.rs` are jurnalele și decontul 300 pe martie, `currency_replica.rs`
intrarea în euro cu plata și reevaluarea ei, `stock_replica.rs` costul stocului, iar `payroll_replica.rs` plata unui
salariat cu normă întreagă, a unuia cu timp parțial și un concediu medical. Alte sesiuni: `retail_replica.rs` (gestiune
la preț de vânzare), `production_replica.rs`, `assets_replica.rs` (operații cu imobilizări), `sale_types_replica.rs`,
`landed_replica.rs` (cheltuieli de transport), `income_replica.rs` (zilier, drepturi de autor, arendă),
`count_replica.rs` (bonuri, obiecte de inventar, inventariere), `value_replica.rs` (gestiune global-valorică) și
`abroad_replica.rs` (import și export).

Coloanele și butoanele a 60 de ecrane au fost scrise la 27 decembrie 2026.

## Situații financiare

| Ce s-a văzut | LibreConta |
|---|---|
| „...” de pe un rând deschide formula lui: `(5112, d) + (512, d)`, `r9 + r11 - r13`, `max(r1 + r2 - r7a, 0)`; `d` și `c` sunt solduri, iar la clasele 6 și 7 rulaje; merg și analitice ca `(4428.M, c)` | la fel; se citește și scrierea mai scurtă a primelor versiuni, `5112,d + r009` |
| Formularul 40 are patru formule pe rând: Sold inițial, Creșteri, Reduceri, Sold final | la fel; un „Sold final” gol este suma primelor trei, cum cere formularul |
| O formulă care numește un rând inexistent dă un mesaj cu formula și „Actualizare formule” | la fel, înainte de salvare |
| „Actualizare formule” întreabă, apoi renunță la formulele modificate și la sumele scrise de mână | la fel, pentru data afișată |
| Formularul 30 are cinci pagini; rândurile au conturile în denumire și titluri între ele | la fel |
| O corelație neîndeplinită este roșie și spune `C2:1501 # 999` | roșie, în cuvinte, cu rândul, data și amândouă sumele |
| Note explicative pentru entități mici și mai mari: zece pagini, șase cu tabele, fiecare cu un text | la fel, completate din contabilitate acolo unde se știe suma |

## Diferențe intenționate

1. LibreConta întreabă înainte de a închide o lună care mai are solduri pe conturi de venituri, cheltuieli sau TVA.
2. Conturile 4661 și 4662 păstrează tipul din ordin.
3. Și virgula este separator zecimal.
4. LibreConta folosește literele românești cu diacritice, textele ei și desenele ei. Ferestrele, meniul, locul
   butoanelor și tastele sunt cele din programul de referință.
5. Pașii care înregistrează cheltuieli (stocuri, descărcare, amortizare) sunt refuzați cât timp închiderea cheltuielilor
   și veniturilor este înregistrată. Se anulează întâi aceea. Impozitul se poate anula și înregistra din nou singur, ca
   în programul de referință, iar contul lui se închide apoi din nou. Programul de referință lasă diferența pe 691: cu
   62.00 închis și 116.00 înregistrat din nou, acolo rămân 54.00.
6. Nu se pot adăuga mărfuri într-o lună ale cărei costuri sunt înregistrate sau care a fost închisă fără ele.
7. Un articol făcut de un document, de o plată sau de un pas se poate modifica în jurnal, dar nu și conturile lui de
   terți, TVA și bani: documentul din care vine păstrează acele cifre.
8. Când se devalidează stornarea unei facturi, ce fusese stins prin ea este din nou neachitat.
9. O restituire de bani nu stinge o factură.
10. O scădere a valorii unei imobilizări folosește întâi rezerva din reevaluare și apoi contul 655; programul de
    referință înregistrează toată scăderea pe 6813 și lasă rezerva.
11. Un avantaj în natură taxabil poartă CAS, CASS și CAM, cum spune Codul fiscal; programul de referință îl pune numai în
    baza de impozit. Se înregistrează prin salariu, 6421 = 421 și 421 = 4282 (OMFP 1802/2014, conturile 421 și 642);
    programul de referință înregistrează 6421 = 5328, care este pentru tichete. Contul debitat la plata avantajului se
    poate schimba.
12. Facturile de rată ale unui contract iau înapoi avansul din contul 419, fără să schimbe ce plătește clientul; programul
    de referință îl lasă acolo.
13. Ultima rată a unui contract ia restul, așa că se facturează tot contractul; programul de referință lasă afară 0.01 lei.
14. Următorul număr al unei ieșiri vine după cel mai mare al tuturor ieșirilor, pentru că legea cere o singură secvență.
    Programul de referință propune din nou 1 când intervalul afișat este gol.
15. Casarea obiectelor de inventar se înregistrează la pasul stocurilor din lună, nu la validare.
16. Pierderile din anii trecuți micșorează profitul cu cel mult 70% (Codul fiscal art. 31).
17. Societățile noi pornesc cu 175%, 200% și 25% pentru ore suplimentare, ore suplimentare în zile libere și muncă de
    noapte (Codul muncii art. 123 și 126); programul de referință pornește cu 0%.
18. Procentele concediilor medicale urmează legea. Programul de referință propune 100% pentru accidente de muncă și boli
    profesionale. Confirmate („Suportat din FAAMBP”), Legea 346/2002 dă 80% (100% numai la urgențe, scris de mână), cu
    primele trei zile de la angajator și celelalte din fond, iar programul de referință le pune pe toate pe fond.
    Neconfirmate, codurile 02, 03 și 04 se plătesc ca o boală obișnuită (Ordinul 15/2018 art. 67). Programul de referință
    mai are un tip la 85% pentru un copil de până la 18 ani; codul 92 dă 100% fără impozit pe venit. Indemnizațiile din
    Legea 346/2002 nu datorează CAS (Codul fiscal art. 141 a), normele 4^1 (1)).
19. O reținere nouă propune ca sursă salariul net. Programul de referință propune baza de impozit, ceea ce ar micșora
    impozitul pe venit al cuiva cu poprire. La o reținere din brut se pune o întrebare, la fel la rețineri peste jumătate
    din salariul net (Codul muncii art. 169 (4)).
20. Formularul 205 nu are venituri de felul 22, pentru că ANAF le-a scos.
21. Venitul unei persoane asociate cu o societate se impozitează după regulile societății: 16%, sau cota impozitului pe
    veniturile microîntreprinderilor (Codul fiscal art. 125 (8) și (9)). Programul de referință propune 10%.
22. La importul de articole, `Pret_TVA` este prețul cu TVA, cum spune manualul programului de referință. Programul de
    referință îl păstrează ca preț fără TVA.
23. Un import lasă afară un cod NC sau CPV greșit și o spune pe rând. Programul de referință păstrează orice text. Aici se
    păstrează și denumirile întregi, pe care programul de referință le taie la 100 de caractere, și discountul dintr-un
    fișier de clienți, pe care programul de referință nu îl citește.
24. Un import arată ce a făcut cu fiecare rând și avertizează când codul unui rând este al unui terț cu alt cod fiscal sau
    altă denumire. Programul de referință arată numai un număr. Cu „Actualizez existentele” bifat, articolele iau ce spune
    fișierul, dar nu și denumirea; programul de referință nu schimbă niciun articol.
25. La al doilea import al unui fișier se pune o întrebare. Programul de referință îl refuză.
26. Pagina „Setări diverse” oferă întotdeauna pornirea sumelor din ieșiri de la prețul cu TVA, cum o numește manualul.
27. Fișiere de facturi și de bani: LibreConta citește și date și zecimale scrise altfel, păstrează textele întregi și
    refuză în continuare ce programul de referință completează cu date inventate: acolo, o linie fără text sau fără valoare
    le ia pe ale liniei dinainte, un preț rămâne lângă o valoare pe care nu o dă, iar o ieșire fără numele clientului face
    un client gol. O linie liberă fără cont ia contul liniei libere dinainte, nu contul unui articol.
28. O încasare sau o plată nu se asociază peste ce mai datorează o factură, este refuzată într-o valută fără curs și merge pe
    contul terțului când nu numește pe nimeni. Programul de referință o asociază peste sumă, înregistrează suma în valută ca
    lei și folosește contul 581, care este pentru viramente între conturile proprii. Aici se stinge și o factură de intrare
    numită prin numărul ei, ceea ce programul de referință nu a făcut.
29. „Anulare import” ia înapoi orice import, și de terți și articole, și cere întâi devalidarea. Programul de referință îl
    oferă numai pentru documente și bani, șterge și ce este validat și lasă terții pe care i-a adăugat.
30. Pe bonul fiscal se folosesc codurile de plată din fabrică ale fiecărui program (FiscalNet: card 2, credit 3). Programul de
    referință pornește cu codul 3 pentru card. Codurile se pot schimba în „Setări comerciale”.
31. Numărul unui contract de muncă rămâne unic, pentru că importurile din REGES, Revisal și fișiere potrivesc contractele
    după el. Un număr pe care o societate preluată îl are de două ori nu oprește o modificare. Programul de referință nu îl
    verifică.
32. O lună are un singur stat de salarii. Programul de referință acceptă un al doilea pentru aceiași oameni, ceea ce ar da
    deducerea personală de două ori (Codul fiscal art. 77) și ar dubla contabilitatea și declarația 112.
33. Lista „Impozitat” are trei valori. Scutirile pentru programatori, construcții și agricultură sunt abrogate, iar cea
    sezonieră trimite la Legea 170/2016, abrogată și ea.
34. Simularea salariului scade partea netaxabilă a salariului minim, ca statul de salarii. Programul de referință o lasă
    înăuntru.
35. Concediul medical este timp lucrat pentru zilele de concediu de odihnă (Codul muncii art. 145).
36. Un decont 300 ia soldurile celui salvat dinainte, dacă utilizatorul nu spune „Nu”. Programul de referință pornește cu
    „Nu”.
37. Pro-rata ia numai din intrările marcate pentru ea (tipurile P și I), cum spune art. 300 din Codul fiscal. În programul de
    referință, o pro-rata de 100 deduce mai puțin decât niciuna.
38. Decontul special 301 este refuzat unui plătitor de TVA (Codul fiscal art. 324).
39. Impozitul pe veniturile microîntreprinderilor se calculează pe fiecare trimestru (Codul fiscal art. 56). Programul de
    referință calculează de la începutul anului și înregistrează diferența.
40. Jurnalele de TVA iau un debit al lui 4427 sau un credit al lui 4426 scris de mână ca linie negativă, cum spune manualul
    programului de referință; programul de referință a lăsat un debit al lui 4427 în afara jurnalului de vânzări.
41. „TVA deductibilă” scade TVA care nu se poate deduce, ca să se potrivească cu contabilitatea și cu decontul; calculatorul
    programului de referință nu o face.
42. O plată nu se poate asocia unei facturi peste ce este neachitat pe ea. Programul de referință o acceptă și apoi propune să
    șteargă legătura ca diferență.
43. Un furnizor cu facturi cu TVA la încasare se plătește în întregime pe facturi: banii care nu numesc nicio factură ar lăsa
    TVA neexigibilă pentru totdeauna. Programul de referință îi salvează.
44. Lista de valute a situației clienților spune „Toate ieșirile - lei”; programul de referință spune acolo „Toate intrările -
    lei”.
45. Un bon cu codul fiscal al societății (tipul C) intră în declarația 394 ca factură simplificată; programul de referință îl
    lasă nebifat.
46. Monetarul are și bancnota de 20 de lei, pe care programul de referință nu o are.
47. Numărul de recepție al unei intrări continuă tot anul; programul de referință pornește din nou de la 1 într-un interval nou.
48. Anularea asocierii unei plăți întreabă întâi, iar înainte de schimbarea unei legături dintr-o lună închisă se pune o
    întrebare; programul de referință nu face niciuna.
49. Declarația 100 arată obligațiile care se pot declara pentru lună; programul de referință le arată pe toate în fiecare
    lună. Impozitul pe profit din ea este cel din contabilitate pentru trimestru (Codul fiscal art. 41 (1)). Programul de
    referință îl calculează din nou, așa că suma lui poate diferi de contabilitate.
50. Impozitul pe veniturile microîntreprinderilor pentru ultimul trimestru se plătește până la 25 ianuarie, începând cu 2026
    (Codul fiscal art. 56 (1)). Validatorul ANAF din 14.09.2026 cere acolo tot 25 iunie; ecranul o spune.
51. Un ordin de plată cuprinde numai obligații ale unui singur cont de trezorerie: `5503` este contul unic, iar orice alt cod
    bugetar are contul lui.
52. Formulele declarației 101 numesc și ce calculează pagina de impozit, ca `(6022, n)` sau `[pierdere]`, pentru că limitele
    și excluderile ei nu sunt rulaje. Programul de referință pune 754, 7813 și 7814 la venituri din exploatare și încă o dată
    ca micșorare a cheltuielilor de exploatare; aici intră o singură dată.
53. O parte a unui rând din declarația 101 („din care”) ridică rândul însuși când acesta este mai mic, pentru că formularul o
    cere.
54. O lună trecută se poate vedea în ecranul de închidere, cu articolele, impozitul și declarațiile ei. Impozitul se calculează
    după regimul pe care îl arată articolul ei, și dacă societatea l-a schimbat între timp.
55. Fereastra ordinelor de plată la buget deduce un cont de trezorerie din altul al aceleiași unități și o spune. Ordinul
    tipărit nu are cod de bare.
56. Formularul 20 nu are rândul 1b (cifra de afaceri realizată în România): ordinul 2036/2025 l-a scos, iar structura ANAF îl
    vrea gol. Programul de referință îl arată încă.
57. Corelațiile urmează documentul de structură al ANAF pentru S1002, S1003 și S1005. Programul de referință arată o parte
    din ele.
58. Un descoperit de cont bancar este o datorie în bilanț; programul de referință îl scade din disponibil. OMFP 1802/2014 nu
    permite compensarea lor.
59. Formularul 30 ia conturile 436, 4661, 4662 și 467 cum le numește ordinul 2036/2025.
60. Nota 3 ia profitul din formularul 20 și arată cât a rămas din el. În programul de referință profitul este suma părților de
    dedesubt.
61. Nota 2 are și conturile 1515 până la 1517 și ajustările imobilizărilor, așa că totalurile ei se potrivesc cu formularele.
62. Nota 4 nu arată niciun rezultat până când cheltuielile nu sunt împărțite pe funcții, și spune cât a rămas de împărțit.
63. „Descărcare manuală” se deschide completată: întâi lotul care expiră primul, apoi după metoda de stoc. După devalidarea
    unui document tabelul mai are ce s-a ales; programul de referință uită. Când este o singură intrare, nu se întreabă nimic.
64. Două articole cu același număr PLU ridică o întrebare, iar un lot expirat se vede în tabel.
65. La condiții speciale de muncă, declarația 112 cere codul condiției (nomenclatorul 7, Legea 360/2023 art. 28). Programul de
    referință le declară cu codul 0. Partea salariului minim fără contribuții stă și în rândurile C1_21 și B2_6S, pe care le
    cere validatorul ANAF.
66. O zi din pontaj poate avea un cod de concediu sau ore cu cod (CO, 5N), iar toate totalurile se numără din zile. Programul de
    referință ține totalurile codurilor pe lângă zile: 24 de ore de concediu fără plată scrise în stat dau 160 de ore lucrate și
    24 nelucrate într-o lună de 160. Aici o notă numește orele pe care nu le arată nicio zi. „Actualizare date” întreabă întâi
    când cineva a scris în pontaj; programul de referință scrie peste.
67. Un tip predefinit de ore sau de drept poate primi alt nume, un procent și „Blocat”, dar „Șterg” numai îl blochează, pentru
    că statele îl țin după locul lui. Programul de referință îl șterge. Drepturile păstrează și marcajele pentru ce se datorează pe
    ele (CAS, CASS, impozit, CAM), pe care programul de referință nu le arată.
68. Lista sporurilor permanente este liberă, nu 20 de locuri fixe. Un spor cu tip oficial merge la REGES cu procentul sau suma
    lui. Unul al angajatorului nu merge, pentru că identificatorul lui îl dă numai REGES.
69. „Cadouri” din fereastra tichetelor sunt neimpozabile până la 300 de lei de persoană și de sărbătoare din art. 76 (4) a) din
    Codul fiscal, care se alege pe linie; restul se impozitează ca avantaj în natură. „Alte avantaje” și „Educație timpurie”
    intră în cei 33% din art. 76 (4^1). Programul de referință nu impozitează niciuna, la nicio valoare, iar „Tichete cadou”
    întotdeauna. Ca în programul de referință, aceste feluri nu se înregistrează din stat; declarația 112 le are pe rândurile
    E3_69, E3_86, E3_87 și E3_90.
70. La cost mediu, bucățile pe care o linie le ia dintr-un lot costă media acelui lot în gestiune. Programul de referință le ia la
    prețul fiecărei intrări, deși stocul se ține la medie: 12 bucăți în valoare de 148.00 ar ieși cu 160.00.
71. O înregistrare din registrul zilierilor păstrează cel puțin opt ore de plată (Legea 52/2011), și când s-a lucrat mai puțin,
    iar orele, plata pe oră și suma brută trebuie să se potrivească. Tabelul de jos din „Salariați” are și suma netă a autorilor,
    arendatorilor și sportivilor, și bazele de CAS și CASS acolo unde contractul lor le cere.
72. La inventarul intermitent o intrare se înregistrează pe contul de cheltuieli (607 = 401), cum spune OMFP 1802/2014 pct. 291
    (3). Programul de referință a înregistrat, cu această metodă, o intrare importată 371 = 401.
73. O linie de reglare a descărcării primește o valoare scrisă de mână. Programul de referință calculează valoarea și nu păstrează
    una scrisă. Lăsată goală, valoarea rămasă fără cantitate se calculează și aici.
74. „Actualizare din documente” a plajelor de numere lasă loc după numerele folosite. Programul de referință încheie plaja la
    ultimul număr folosit. O plajă care se încheie acolo nu mai are număr următor, iar decizia de numerotare alocă numerele anului,
    nu pe cele deja date.
75. Avertizarea de stoc minim se uită la stocul de după document. Programul de referință se uită înainte și scapă vânzarea care
    coboară sub el.
76. Un import de linii de document cu un rând refuzat sau necunoscut nu ia nimic și numește rândurile. Programul de referință lasă
    afară un astfel de rând fără niciun cuvânt.
77. Devalidarea unei intrări scoate bonul pe care l-a făcut. Programul de referință îl lasă validat, împotriva propriului manual.
78. O imobilizare cu operații sau cu amortizare înregistrată nu se șterge, nu se casează mai multe obiecte de inventar decât sunt în
    folosință, iar un cod de gestiune nu se poate folosi de două ori. Programul de referință le permite pe toate trei.
79. Un articol primește un singur preț de vânzare pe zi: al doilea proces-verbal pentru aceeași dată nu se validează. Programul de
    referință le validează pe amândouă.
80. O deplasare nu se poate încheia înainte de a începe. Programul de referință o salvează cu diurnă negativă.
81. În străinătate, un rest de exact 12 ore este o jumătate de zi de diurnă, pentru că HG 518/1995 dă ziua întreagă peste 12 ore.
    Limita neimpozabilă își păstrează cele două zecimale, așa că rotunjirea nu o poate depăși. Programul de referință le rotunjește
    în sus pe amândouă.
82. Limita deductibilă a cheltuielilor cu mașina ia numai amortizarea înregistrată. Programul de referință pune și o lună în care
    mașina nu era încă în contabilitate.
83. Plata în lei a unei diurne înregistrează partea neimpozabilă pe 625. Programul de referință nu înregistrează nicio cheltuială.
84. Un beneficiar real are peste 25% din societate, sau o controlează altfel și este marcat; programul de referință ia și 25%. Fără
    niciunul, se declară toți administratorii (Legea 129/2019 art. 4 (2) (a)); programul de referință nu arată pe nimeni. Cotele
    peste 100% în total sunt refuzate.
85. O componentă fără stoc suficient se ia cât ajunge stocul, și numai restul din înlocuitorul ei. Programul de referință
    înlocuiește toată linia.
86. Impozitul unei cumpărări de la o persoană se reține ca în programul de referință, cu trei diferențe. Un furnizor care are un
    contract de arendă în „Salariați” nu se mai impozitează la intrare, pentru că o face ecranul arendelor. Impozitul unui dividend
    merge în declarația 100 cu plata lui, sau cu decembrie (art. 97 (7)). Deșeurile care nu sunt metale nu se impozitează (art. 62
    f)), așa că nu apar în declarația 205.
87. Un asociat salvat devine furnizor numai după o întrebare. Programul de referință adaugă furnizorul pe loc.
88. Cursurile vin de la BNR, sursa oficială, sau de la Banca Centrală Europeană. Programul de referință mai oferă infovalutar.ro, un
    site privat care repetă cursurile BNR.
89. „Client-Server” nu are setări de stație: nici adresa serverului, nici dosarul lui de date. Pe o stație nu se instalează nimic:
    browserul ei deschide adresa serverului. Pagina are în schimb setările serverului: cine ajunge la program, numele, HTTPS,
    sesiunile deschise și pornirea cu calculatorul. Vedeți [server.md](server.md).
90. „Curățare” la conturi scoate numai analiticele nefolosite, ca planul din lege să rămână, și păstrează un produs care are rețetă.
    Datele se salvează înainte de orice curățare.
91. O intrare în valută de tip N, U sau H din Uniune rămâne în jurnal la 2-3 și pe rândul 24, iar D390 nu o ia. Programul de
    referință o declară ca achiziție de bunuri, deși înregistrează TVA pe furnizor (Codul fiscal art. 268 (8) (c), 308, 311 (3) și
    325).
92. O intrare de tip L din Uniune este cu taxare inversă (art. 308). Programul de referință îi înregistrează TVA pe furnizor și
    declară totuși achiziția.
93. O intrare de tip E nu este în D390, pentru că declarația nu ia serviciile din art. 278 (4) și (7) (art. 325). Programul de
    referință o arată acolo ca bunuri.
94. O ieșire de tip W este în jurnal, pe rândul 1 al decontului 300 și în D390, pentru că un transfer din art. 270 (10) este o
    livrare în Uniune (art. 325 (1) (a)). Programul de referință o lasă afară din toate trei.
95. SAF-T: baza unei intrări deductibile pe jumătate are două coduri de taxă, câte unul pentru fiecare jumătate (341104 și 391104).
    Programul de referință scrie 301104, codul deducerii integrale. Un analitic cu litere, ca 446.CV, se raportează pe contul lui din
    lista ANAF, pentru că `AccountID` trebuie să fie un număr.
96. SAF-T: o linie de factură care ia ceva înapoi are o sumă pozitivă pe partea cealaltă, cum spun răspunsurile 151 și 152 ale
    ANAF. Codul de taxă presetat al unui cont merge numai la un articol care nu are taxa lui.
97. Baza unui concediu medical are nevoie de toate cele șase luni dinaintea lui, fiecare dintr-un stat validat, sau de zilele și
    venitul scrise pe certificat. O lună fără stat validat apare goală și se pune o întrebare la salvarea certificatului. Programul
    de referință calculează din lunile pe care le are, și din state deschise. O lună fără plată este zero în amândouă (Ordinul
    15/2018 art. 62, exemplul 3).
98. Un certificat care continuă unul de la alt angajator are seria, numărul și prima zi a aceluia. Ziua dă procentul după lungimea
    episodului, zilele plătite de angajator și `Data_CMI` din declarația 112. Programul de referință are numai seria și numărul.
99. Indemnizația unei zile se arată exact (111.375). Programul de referință o taie la două zecimale (111.37); suma plătită se
    calculează din media zilnică în amândouă.
100. „Operare rapidă” din ieșiri se deschide și fără o ieșire aleasă și poate începe una nouă. Programul de referință refuză.
101. Fișa coeficientului K ia „Sold final 371” din contabilitate. Cu rulajele întregului an, soldul inițial plus rulajul minus
     descărcarea unei singure luni ar lăsa afară descărcările dinainte.
102. În balanța pe activități soldurile de la 1 ianuarie nu țin de nicio activitate, iar în balanța într-o valută un cont care nu se
     ține în ea, ca 371, pornește în fiecare an de la zero. Ce face programul de referință în al doilea an nu s-a văzut.
103. „Cifra de afaceri TVA” este suma bazelor din jurnalul de vânzări (art. 310 (2) Cod fiscal). Programul de referință a arătat cu
     100.00 mai mult la aceeași societate: venit pe 704 trecut din 472, fără factură în jurnalul de vânzări.
104. Un formular de tipărire păstrează cel puțin zecimalele cerute la cantități și prețuri (3 și 4, ca în programul de referință). Un
     număr care are mai multe le păstrează, ca înmulțirea cantității cu prețul să iasă întotdeauna pe hârtie.
105. „Fără tipărirea valorilor” merge numai la un aviz. O factură poartă prețurile și valorile ei prin lege (art. 319 alin. (20) lit.
     i)).
106. Un certificat de garanție are un text implicit de condiții, pe care utilizatorul îl schimbă. Programul de referință are marcaje
     goale.
107. Locurile de pe o factură și o chitanță pretipărită sunt în milimetri, pentru o imprimantă cu pagini. Programul de referință
     numără rânduri și caractere, pentru o imprimantă matriceală.
108. Codul de bare al celui care încasează lipsește de pe o stornare, pentru că acolo nu se încasează nimic. Programul de referință îl
     tipărește pe orice factură pentru care este pusă bifa.
109. Declarația 112: un salariat cu timp parțial este asigurat pentru șomaj, cu o bază (Legea 76/2002 art. 19 și 34 (1^2)). Programul de
     referință declară 2 (neasigurat) și 0. Venitul brut (`A_sal2`) păstrează partea netaxabilă a salariului minim, pentru că structura
     ANAF îl cere egal cu `E3_8`; programul de referință o scade acolo. Baza pentru șomaj o lasă afară în amândouă (ordinul
     605/95/928/2314/2026, rândul 13).
110. Comanda unei producții variabile arată ce au consumat notele ei. În programul de referință coloana „Consumuri” rămâne 0.00. Un preț
     nou al unei comenzi lasă notele pe care le are; programul de referință îi dă și comenzii prețul vechi înapoi când se devalidează o
     notă. O comandă se poate închide: atunci toate notele ei sunt validate, așa că nimic din ea nu rămâne în curs.
111. Importul unei liste de produse ia toate rândurile sau niciunul, și întreabă înainte de a face note care există deja.
112. Se acceptă o lună de început mai târzie a stocului inițial, ca în programul de referință, dar nu una închisă. Când articolele au
     mișcări înainte de ea, validarea întreabă, pentru că stocul s-ar pune de două ori. Prețul de vânzare din tabel este cel al
     articolului: altul ridică o întrebare, și toate liniile articolului îl arată.
113. Bonurile unei intrări țin cont de ce au luat bonurile dinainte ale aceleiași intrări, așa că legătura nu oferă niciodată o bucată
     de două ori; când nu a mai rămas nimic, le deschide pe cele făcute înainte.
114. Un număr de inventar pe care îl au două imobilizări preluate, sau care lipsește, se înlocuiește cu următorul liber, iar raportul
     preluării numește imobilizarea.
115. O inventariere la un preț de vânzare nou înregistrează diferența la prețul vechi și apoi schimbarea de preț pentru ce a rămas.
     Programul de referință înregistrează numai diferența, așa că 371 păstrează prețul vechi.
116. O imobilizare scrisă după ce s-au închis luni se amortizează de la prima lună deschisă. Programul de referință ia lunile închise ca
     înregistrate, fără să le înregistreze.
117. Antetul unei inventarieri cu linii își păstrează numai data și gestiunea; explicația se poate schimba. Programul de referință nu
     schimbă nimic la el.
118. Stingerea prin stornare a unei facturi în valută la alt curs își înregistrează diferența de curs (OMFP 1802/2014). Programul de
     referință nu înregistrează niciuna.
119. O operație nevalidată a unei imobilizări vine și ea din SAGA C, tot nevalidată, așa că nu schimbă nimic până când o validează
     cineva.
120. O imobilizare corporală vândută în alt stat membru din contul ei (21, 22, 23) este o livrare de bunuri în 300 și 390 (Codul fiscal
     art. 270). Programul de referință o ia ca serviciu. Despăgubirile și penalitățile (7581) nu sunt în niciuna, pentru că sunt în
     afara TVA (art. 286 (4) b)); programul de referință le lasă afară din 390 și le pune pe rândul 3.1 din 300.
121. O factură dintr-o lună trecută se declară în formularul 390 al acelei luni, ca în programul de referință, și amândouă lunile o spun
     într-o notă.
122. Întrebarea despre o imobilizare, de după „Validez”, numește linia și vine numai la imobilizările care se amortizează: nu la
     terenuri.
123. e-Transport: tipurile pe care le are numai programul de referință (11, 13, 21, 23, 31, 32, 41, 51) se declară ca operațiunea ANAF
     care sunt. Scopurile sunt cele pe care ANAF le primește pentru fiecare tip; programul de referință le oferă pe toate. Un transport
     anunțat cu mai mult de trei zile înainte de a începe ridică o întrebare.
124. Intrastat: un articol returnat primește natura 2 și 2.1. Programul de referință o pune numai pe prima.
125. Un tabel de facturi se grupează după număr, dată și terț, așa că niciun rând nu trece la alt terț. Programul de referință grupează
     numai după număr și ia terțul primului rând.
126. Un rând dintr-un fișier de linii care nu se potrivește cu niciun articol, nici după codul de bare, nici după cod, se importă ca linie
     liberă și se arată înainte de „Import”. Programul de referință renunță la unele dintre aceste rânduri, la un fel dintre ele fără
     niciun mesaj.
127. „Verificare” pentru un terț din alt stat întreabă VIES numai după ce un administrator a pornit VIES pentru societate.
128. Un discount în valută este exact suma scrisă. Programul de referință îl împarte linie cu linie și poate pierde 0.01.
129. Orele de absență nu micșorează baza minimă de CAS și CASS: ea urmează zilele contractului activ (Codul fiscal art. 146 (5^6)). Un
     contract suspendat pentru ele (Codul muncii art. 51 (2)) este aici concediu fără plată sau suspendare.
130. La un salariu lunar sub salariul minim pentru orele lui se pune o întrebare (Codul muncii art. 164 (2)).
131. Un episod de boală pierde o singură zi, nu câte una pentru fiecare certificat, de la 18 mai 2026, iar codurile 12 și 14 nu pierd
     niciuna din iunie (OUG 91/2025 art. II, scrisoarea CNAS din iulie 2026).
132. La autorii, arendatorii și asociații cu venit net peste șase salarii minime într-un an și fără bază de CASS se pune o întrebare (Codul
     fiscal art. 174^1 (3)).
133. Intrastat arată și bunurile fără articol sau fără cod NC, și cele cumpărate pentru uz propriu, și le cere codul. Programul de
     referință ia numai articole cu cod.
134. Penalitatea unui contract se poate calcula la valoarea fără TVA și se poate înregistra, 461 = 7581, fiecare parte o singură dată.
135. O factură numește regimul marjei pentru opere de artă sau pentru antichități, și scutirea din art. 292 a unei societăți neplătitoare
     de TVA, când acestea sunt alese în „Setări de tipărire”.
136. La o persoană juridică fără scop patrimonial cu activitate economică se pune o întrebare despre cheltuielile care nu au un cont de
     rezultat al lor, înainte de a fi închise în 1211 (OMFP 3103/2017 pct. 334).
137. DUKIntegrator: programul de referință îl are în dosarul lui, cu cinci declarații (112, 205, 390, 394 și 406), și cere un Java
     instalat pe calculator; fără Java nu spune nimic. LibreConta îl aduce de la ANAF la cerere, cu toate declarațiile pe care le scrie,
     cu un Java numai pentru el, și caută versiuni noi cel mult o dată pe zi. Ordinea este aceeași: verificarea, mesajul, apoi, când nu
     sunt erori sau atenționări, dosarul și fereastra cu declarația aleasă. Deschiderea se poate opri din Întreținere BD, General.
138. „Declarații ANAF”: la programul de referință este o aplicație separată, descărcată din meniul Diverse. Aplicația nu a fost
     văzută: ecranul de aici urmează manualul ei public. Diferă intenționat: PIN-ul nu trece prin program, îl cere Windows sau
     programul tokenului; înainte de depunere apare lista declarațiilor; o depunere întreruptă rămâne „nesigură” și nu se repetă
     singură; aceeași declarație nu pleacă a doua oară dintr-un alt dosar sau din copia societății; recipisele stau în contabilitate;
     cine nu vede salariile nu vede nici declarația 112. Lipsesc: potrivirea recipiselor care stau deja în dosar (scrieți ID-ul, iar
     programul aduce recipisa), tipărirea lor direct din program (se salvează ca PDF), transferul în FGO, pentru care nu există un
     document public, asistența la distanță a producătorului și ce este în „Operații speciale”, pe care manualul nu îl descrie.
     Numele semnatarului este citit din PDF; semnătura o verifică ANAF, nu programul.
139. SAGA WEB: programul de referință lucrează direct pe baza de date din SAGA WEB și nu ține o copie. LibreConta nu folosește acea
     legătură, care este a producătorului și nu are o descriere publică. Citește o arhivă, sau listele, balanța și stocurile pe care serviciul
     public al SAGA WEB le dă unui utilizator cu cheie. Serviciul nu a fost întrebat de noi: purtarea lui este cea din documentația
     publică (30 decembrie 2026). Diferă intenționat: lunile de dinainte vin numai ca solduri, iar societatea începe validată și
     comparată.
140. Formularele editabile ale ANAF: ca în programul de referință, „Generare PDF” pune formularul într-un dosar, scrie lângă el un
     fișier `.xdp` cu datele, arată un mesaj și îl deschide în Adobe Reader. Diferă intenționat:
     - formularele vin de la ANAF la prima folosire și se verifică cu o sumă de control; pentru lunile mai vechi decât cele din
       `crates/core/data/forms/forms.tsv` nu există formular și se propune fișierul XML;
     - mesajul arată și ce ar opri fișierul XML oficial; programul de referință tace;
     - unde ecranul nu are „Generare XML”, mesajul o are, pentru cine nu are Adobe Reader;
     - un formular modificat și salvat nu este suprascris; dosarul este cel al societății, cu `D112` și `D710` în loc de `D112_202606`
       și `D100`; nu se scrie și un fișier `_IMPORT.XML`;
     - fără județ, câmpul rămâne gol, pe când programul de referință alege primul din listă; adresa de e-mail și codul CAEN ajung în
       câmpurile lor;
     - la 710 se completează și rândurile corectate; „Generare PDF 710” deschide întâi pagina lor;
     - declarația 112 cere un stat validat, 301 o societate neplătitoare de TVA, 107 și 177 cel puțin un beneficiar;
     - pagina declarației 101 are și „Date pentru 107”, „Date pentru 177” și „Tipărire”;
     - declarația 398 din programul de referință nu a fost văzută; are numai „Generare PDF”, ca în manualul lui;
     - de pe alt calculator se primește o arhivă; pe Linux, telefon și tabletă rămân „Generare XML” și PDF-ul făcut de DUKIntegrator.

     La 112 formularul calculează singur două valori pe care fișierul oficial le scrie altfel: suma indemnizațiilor de concediu medical
     (`B3_7C`) și impozitul arendei în totalul pe an (`Timp_E3`). Validatorul ANAF
     (DUKIntegrator, 2 ianuarie 2027) acceptă valorile din fișierul oficial. Programul spune despre ele înainte de deschidere.
