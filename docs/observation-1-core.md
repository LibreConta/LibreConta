# Sesiunea de observare 1: nucleul contabil

**Făcută.** Rezultatele sunt în `observations.md`. Pașii rămân aici, ca sesiunea să se poată repeta pe o versiune mai
nouă a programului de referință.

Scopul: să se vadă ce face programul de referință acolo unde manualul lui tace, ca LibreConta să facă la fel. Pașii se
fac în programul de referință, în containerul Wine sau pe un calculator cu Windows, într-o **societate de test nouă**,
fără date reale. Programul se rulează și se privește. Nu se decompilează și nu se dezasamblează (vezi README).

La fiecare pas se face o captură de ecran și se copiază textul exact al oricărui mesaj.

| Pas | Ce se face | Ce trebuie aflat | Rânduri |
|---|---|---|---|
| 1 | Configurare societăți: se adaugă `TEST REPLICA SRL`, codul fiscal `RO1234`, apoi `1234` | `RO` este refuzat sau scos? Se verifică cifra de control? Codul `0001` se poate modifica? | A-0072, A-0075 |
| 2 | Se deschid „Conturi automate” și „Setări diverse”, fără nicio schimbare | Toate câmpurile și valorile lor implicite | A-0121, A-0122, A-0127 |
| 3 | Preluare date contabile, început `2026-01`: 5121 debit `1500,50`, 1012 credit `1500,00`. Se apasă „Validare” | Mesajul exact când totalurile diferă | A-0173, A-0174 |
| 4 | Se scrie o sumă și pe 5121, și pe un 5121.1 nou, apoi se apasă „Validare” | Este oprit sau se pune de două ori? | A-0175 |
| 5 | Se corectează la 5121 = 1012 = `1500,50` și se validează | Ce meniuri se deschid | A-0163 |
| 6 | Plan de conturi: se încearcă adăugarea lui `51211` și a lui `442.1`. Apoi se exportă tot planul (CSV sau XLS) | Sunt refuzate? Denumirile și funcțiunile tuturor conturilor, mai ales clasele 6, 7 și 8 | A-0176, A-0327, A-0333, A-0337 |
| 7 | Articole contabile: se deschide lista „Tipul”. Se aleg 607 și 371 și se privește „Explicație” | Toate tipurile; explicația automată | B-0014, B-0015 |
| 8 | 05.01.2026, F 1: `% = 401`, liniile 371 `1000` și 4426 `210`. Se salvează o dată cu antetul `1000`, apoi se folosește „Egalizare” | Ce se întâmplă când antetul diferă de linii | B-0017 |
| 9 | Se încearcă un articol compus cu 5311, unul cu suma `0`, unul cu `-10` (apoi se șterge) | Mesajele; se acceptă sume negative? | B-0010, B-0020 |
| 10 | 20.01.2026: 4111=707 `1500`, 4111=4427 `315`, 607=371 `1000` | Date pentru pașii următori | |
| 11 | Balanțe pe ianuarie: sintetică, analitică, de gradul 1. Apoi 401 la „Fără analitice”. Fiecare se tipărește în PDF | Coloanele, alegerile din „serii de egalități”, totalurile | D-0435, D-0436, D-0441 |
| 12 | Fișa contului 4111 (Standard și T), Cartea Mare, Registrul jurnal, Registrul inventar: se tipăresc în PDF | Coloanele și așezarea | D-0425, D-0426, D-0456, D-0571, D-0581 |
| 13 | Închidere lună: se apasă întâi „Validare închidere lună” | Ce operații sunt obligatorii? | D-0339 |
| 14 | Se validează „Închidere TVA”, apoi închiderea cheltuielilor și veniturilor. După fiecare se apasă NC | Articolele exacte, data, numărul documentului, explicația | D-0323, D-0332 |
| 15 | Se adaugă 628=401 `50` la 31.01.2026, apoi se închide luna | Se observă înregistrarea târzie? | D-0339 |
| 16 | Se devalidează în altă ordine decât cea inversă | Ordinea este impusă? | D-0338, D-0340 |

Ce se așteaptă în LibreConta pentru aceleași date: rulaj total înainte de închidere 4.025,00; TVA de plată 105,00;
profit pe contul 121 500,00 (450,00 cu înregistrarea târzie). Orice diferență este o constatare.

Cifrele balanței din această sesiune sunt în `crates/core/tests/data/reference-balances.tsv`. Ele cuprind încă o
înregistrare față de tabelul de mai sus: 25.01.2026, 401=609 `50`.
