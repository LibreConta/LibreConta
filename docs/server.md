# LibreConta pe un server

Un server este un calculator care stă pornit și ține datele. Colegii deschid programul în browser, de pe calculatoarele lor. Pe
calculatoarele lor nu se instalează nimic.

Ghidul este pentru cine se ocupă de calculatoarele firmei. Aveți nevoie de drepturi de administrator pe server.

## Cuprins

- [Ce vă trebuie](#ce-vă-trebuie)
- [Instalare pe Linux](#instalare-pe-linux)
- [Instalare pe Windows](#instalare-pe-windows)
- [Cine ajunge la program](#cine-ajunge-la-program)
- [HTTPS cu un certificat gratuit](#https-cu-un-certificat-gratuit)
- [HTTPS cu certificatul firmei](#https-cu-certificatul-firmei)
- [HTTPS printr-un proxy](#https-printr-un-proxy)
- [Ce deschideți în router și în firewall](#ce-deschideți-în-router-și-în-firewall)
- [Pasul al doilea și sesiunile](#pasul-al-doilea-și-sesiunile)
- [Adresa de răspuns pentru ANAF](#adresa-de-răspuns-pentru-anaf)
- [Copia de siguranță](#copia-de-siguranță)
- [Actualizarea](#actualizarea)
- [Ce refuză programul și de ce](#ce-refuză-programul-și-de-ce)
- [Ce nu a fost încercat](#ce-nu-a-fost-încercat)

## Ce vă trebuie

- Un calculator cu Linux și systemd (programul din Linux care pornește serviciile), sau cu Windows 10 sau mai nou, pe 64 de
  biți.
- Pentru acces din internet: un nume din domeniul firmei, de exemplu `conta.firma.ro`, și acces la setările routerului.

Un serviciu este un program pe care îl pornește sistemul. Merge și când nimeni nu a intrat în cont.

## Instalare pe Linux

Luați arhiva pentru procesorul serverului din [versiuni](https://gitlab.com/LibreConta/libreconta/-/releases): `x86_64`
pentru Intel și AMD, `aarch64` pentru ARM. Programul din ea merge pe orice distribuție. Îl puteți și construi din sursă:
vedeți [Rulare din sursă](../README.md#rulare-din-sursă).

    tar xzf LibreConta-<versiune>-linux-x86_64.tar.gz
    cd LibreConta-<versiune>-linux-x86_64
    sudo install -D -m 755 libreconta-server /opt/libreconta/libreconta-server
    sudo useradd --system --home-dir /var/lib/libreconta --create-home --shell /usr/sbin/nologin libreconta
    sudo chmod 700 /var/lib/libreconta
    sudo /opt/libreconta/libreconta-server --serviciu --data /var/lib/libreconta

`--data` este dosarul cu societățile. El trebuie să existe. Serviciul lucrează ca proprietarul dosarului, aici `libreconta`.
Portul (numărul prin care răspunde programul) este 7340. Pentru alt port adăugați la ultima comandă `--port 8000`.

Ultima comandă scrie fișierul `/etc/systemd/system/libreconta.service`, îl activează și pornește serviciul.

    sudo systemctl status libreconta
    sudo journalctl -u libreconta -n 20
    sudo systemctl stop libreconta
    sudo systemctl start libreconta

Ca serviciul să nu mai existe (datele rămân):

    sudo /opt/libreconta/libreconta-server --fara-serviciu

### Prima parolă

La început programul răspunde numai calculatorului pe care rulează. Un server nu are ecran. Faceți un tunel SSH: un port de pe
calculatorul dumneavoastră duce la un port de pe server, prin legătura criptată SSH.

1. Pe calculatorul dumneavoastră, rulați și lăsați deschis:

        ssh -L 7340:127.0.0.1:7340 utilizator@adresa-serverului

2. Pe server, rulați `sudo journalctl -u libreconta -n 20`. Căutați rândul „Prima pornire. Deschideți
   http://127.0.0.1:7340/#cod=…”.
3. Deschideți acea adresă în browserul de pe calculatorul dumneavoastră. Alegeți parola utilizatorului ADMIN.

Codul se schimbă la fiecare pornire, până când alegeți parola. Luați-l din rândul cel mai nou.
Dacă portul 7340 este ocupat pe calculatorul dumneavoastră, scrieți `-L 7345:127.0.0.1:7340` și deschideți adresa cu 7345.

Apoi creați sau preluați o societate. Fereastra „Întreținere BD”, unde sunt setările de rețea, se deschide numai cu o societate
aleasă.

## Instalare pe Windows

1. Instalați LibreConta cu instalatorul, ca pe orice calculator: vedeți [Instalare pe
Windows](../README.md#instalare-pe-windows).
2. Porniți programul, alegeți parola ADMIN și creați sau preluați societatea.
3. În Administrare, „Întreținere BD”, pagina „Client-Server”, apăsați „Pornește cu calculatorul”.
4. Windows cere acordul unui administrator. Programul se închide și pornește ca serviciu.
5. Deschideți-l din nou din scurtătura lui. Fereastra arată programul care merge ca serviciu.

Se poate face și dintr-un „Command Prompt” pornit ca administrator. Închideți întâi programul. Scrieți căile întregi, cu numele
contului în care ați instalat programul, în locul lui `UTILIZATOR`:

    "C:\Users\UTILIZATOR\AppData\Local\Programs\LibreConta\libreconta-server.exe" --serviciu --data "C:\Users\UTILIZATOR\AppData\Local\LibreConta"

Serviciul lucrează cu un cont propriu, `NT SERVICE\LibreConta`. Acel cont primește drept de scriere numai în dosarul cu date și
drept de citire în dosarul programului.

    sc.exe query LibreConta
    sc.exe stop LibreConta
    sc.exe start LibreConta

Pentru a scoate serviciul, apăsați „Nu mai pornește cu calculatorul” sau rulați programul cu `--fara-serviciu`, ca
administrator. Scoateți serviciul înainte de a dezinstala programul: dezinstalarea nu îl scoate.

## Cine ajunge la program

Alegeți în Administrare, „Întreținere BD”, pagina „Client-Server”. Apăsați „Salvez”. Schimbarea contează imediat.

| Alegerea | Cine ajunge la program | Legătura |
|---|---|---|
| „Numai acest calculator” | nimeni altcineva; așa este la început | nu iese din calculator |
| „Rețeaua firmei” | colegii, în browser | HTTP, necriptat |
| „Și din internet, cu HTTPS” | oricine are un nume de utilizator și o parolă | criptată |

**Rețeaua firmei.** Lăsați goale câmpurile pe care nu le știți. Pagina arată adresa pentru colegi, de exemplu
`http://192.168.1.10:7340`. Programul răspunde așa numai adreselor dintr-o rețea privată: `10.…`, `172.16.…` până la `172.31.…`,
`192.168.…`, și rețelele de tip VPN (o rețea privată peste internet). Cine vine din internet este refuzat.

> [!CAUTION]
> HTTP nu criptează nimic. Cine ascultă în rețeaua firmei poate citi parole și salarii. Nu trimiteți din router portul
> programului.

**Din internet.** HTTPS este legătura criptată dintre browser și server. Are nevoie de un certificat: un fișier care dovedește
numele serverului. Scrieți numele serverului, primul este cel principal, și alegeți cine face HTTPS:

- „Certificat gratuit”: programul îl ia de la Let's Encrypt;
- „Certificatul firmei”: aveți deja fișierele;
- „Un proxy din față”: un alt program face HTTPS, de exemplu nginx sau Caddy.

Înainte de a pleca din firmă, porniți [pasul al doilea](#pasul-al-doilea-și-sesiunile) pentru utilizatorul Admin.

## HTTPS cu un certificat gratuit

Let's Encrypt este o autoritate care dă certificate gratuite. LibreConta îl cere singur. Nu instalați alt program.

Înainte:

1. La firma de la care aveți domeniul, adăugați în DNS (registrul care spune la ce adresă răspunde un nume) o înregistrare A:
   numele, de exemplu `conta.firma.ro`, cu adresa publică a locului unde stă serverul.
2. În router, trimiteți porturile 80 și 443 (TCP) la server.

Apoi, în pagina „Client-Server”:

1. Alegeți „Și din internet, cu HTTPS” și scrieți numele.
2. Alegeți „Certificat gratuit”.
3. Scrieți un e-mail, dacă doriți anunțuri de la Let's Encrypt.
4. Citiți și bifați termenii Let's Encrypt.
5. Apăsați „Salvez”, apoi „Verific legătura”. Pagina spune ce lipsește.

Programul reînnoiește singur certificatul când a trecut două treimi din timpul lui. După un refuz așteaptă o oră, apoi de
două ori mai mult, până la o zi. „Cer acum certificatul” nu mai așteaptă. Cine scrie adresa cu `http://` este trimis la
`https://`.

Numele trebuie să fie public. Pentru un nume ca `conta.local` programul refuză: folosiți certificatul firmei sau un proxy.

## HTTPS cu certificatul firmei

Aveți nevoie de două fișiere în format PEM (text): certificatul, cu lanțul lui, și cheia lui privată.

1. În pagina „Client-Server” alegeți „Și din internet, cu HTTPS”, scrieți numele și alegeți „Certificatul firmei”.
2. Alegeți cele două fișiere din browser, sau scrieți calea lor de pe server.
3. Apăsați „Salvez”.

Când scrieți căile, utilizatorul serviciului trebuie să poată citi fișierele:

    sudo install -o libreconta -g libreconta -m 600 certificat.pem /var/lib/libreconta/certificat-firma.pem
    sudo install -o libreconta -g libreconta -m 600 cheie.pem /var/lib/libreconta/cheie-firma.pem

Programul recitește fișierele la fiecare oră. Un certificat reînnoit este luat fără repornire.
Certificatul trebuie să conțină numele cu care deschideți programul. Fiecare calculator trebuie să aibă încredere în autoritatea
care a semnat certificatul.

## HTTPS printr-un proxy

Un proxy este un program așezat în fața LibreConta. El face HTTPS și trimite cererile mai departe.

1. Alegeți „Și din internet, cu HTTPS”, scrieți numele și alegeți „Un proxy din față”.
2. „Portul pentru proxy” este 7341, dacă nu scrieți altul.
3. „Adresa proxy-ului” este `127.0.0.1` când proxy-ul este pe același calculator. Altfel scrieți adresa calculatorului lui.
   LibreConta ascultă atunci pe portul 7341 în rețea și răspunde numai acelei adrese.

Proxy-ul trebuie să trimită numele (`Host`) și antetele `X-Forwarded-Proto` și `X-Forwarded-For`. Fără ele programul refuză.

Dacă în fața proxy-ului mai stă un proxy, un CDN sau un tunel, `X-Forwarded-For` are mai multe adrese. Cererea este din rețeaua
firmei numai când toate sunt adrese private. Altfel este din internet, de la ultima adresă publică. O adresă care nu se poate
citi înseamnă tot internet.

Caddy, pentru proxy pe același calculator:

```
conta.firma.ro {
    reverse_proxy 127.0.0.1:7341
}
```

nginx:

```
server {
    listen 443 ssl;
    server_name conta.firma.ro;
    ssl_certificate     /etc/ssl/conta.firma.ro.crt;
    ssl_certificate_key /etc/ssl/conta.firma.ro.key;
    client_max_body_size 512m;
    location / {
        proxy_pass http://127.0.0.1:7341;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_read_timeout 20m;
    }
}
```

Pagina „Client-Server” dă aceste două exemple cu numele și portul dumneavoastră.

## Ce deschideți în router și în firewall

| Felul | Porturi pe care routerul le trimite | Spre |
|---|---|---|
| Numai rețeaua firmei | niciunul | |
| Certificat gratuit | 80 și 443 | server |
| Certificatul firmei, din internet | 443; 80 dacă vreți trimiterea de la `http://` la `https://` | server |
| Proxy | porturile pe care ascultă proxy-ul, de obicei 80 și 443 | calculatorul proxy-ului |

Nu trimiteți niciodată din router porturile 7340 și 7341.

Alte numere de port se scriu în „Alte porturi și altă adresă”. Let's Encrypt întreabă din internet numai la 80 sau 443. Alte
numere sunt bune numai dacă routerul trimite 80 și 443 la ele.

Dacă serverul are un firewall (filtrul care închide porturile), deschideți porturile și acolo. Pe Linux cu `ufw`:

    sudo ufw allow 80/tcp
    sudo ufw allow 443/tcp

Pe Windows, un serviciu nu afișează întrebarea de acces. Adăugați regula ca administrator, numai pe cea de care aveți nevoie:

    netsh advfirewall firewall add rule name="LibreConta retea" dir=in action=allow protocol=TCP localport=7340 profile=private,domain
    netsh advfirewall firewall add rule name="LibreConta internet" dir=in action=allow protocol=TCP localport=80,443
    netsh advfirewall firewall add rule name="LibreConta proxy" dir=in action=allow protocol=TCP localport=7341 remoteip=ADRESA-PROXY-ULUI

Prima regulă este pentru rețeaua firmei. A doua este pentru HTTPS cu certificat. A treia este pentru un proxy de pe alt
calculator.

## Pasul al doilea și sesiunile

Pasul al doilea este un cod de 6 cifre de pe telefon, cerut după parolă. Un Admin intră din internet numai cu el.

1. Din rețeaua firmei, apăsați „Contul meu”, sus în dreapta, apoi „Pornesc pasul al doilea”.
2. Scanați pătratul cu o aplicație de coduri de pe telefon și scrieți codul.
3. Notați cele 8 coduri de rezervă. Fiecare merge o singură dată. Nu se mai arată.

Ceilalți utilizatori îl pornesc dacă doresc. Cine a pierdut telefonul și codurile cere unui Admin: Administrare, „Utilizatori”,
„Opresc pasul al doilea al utilizatorului”.

Dacă ADMIN și-a pierdut parola sau telefonul, pe server:

    sudo systemctl stop libreconta
    sudo -u libreconta /opt/libreconta/libreconta-server --data /var/lib/libreconta --parola-noua
    sudo systemctl start libreconta

Programul cere o parolă nouă pentru ADMIN și oprește pasul al doilea al lui.

O sesiune este o intrare în program care nu s-a încheiat. Pagina „Client-Server” arată „Sesiuni deschise”: cine, de unde, cu ce
browser și de când. „Închid sesiunea aleasă” o încheie. O sesiune se încheie singură după o oră fără cereri, sau după 12 ore.

## Adresa de răspuns pentru ANAF

ANAF trimite utilizatorul înapoi numai la o adresă pe care ați înregistrat-o. Cu HTTPS, adresa este
`https://conta.firma.ro/anaf/callback`, cu portul în ea dacă nu este 443. Pagina „Client-Server” o arată, cu butonul „Copiez”.

1. În contul ANAF, la aplicația LibreConta, puneți acea adresă la „URL de callback”.
2. Dacă schimbați numele sau portul, adăugați și adresa nouă.

Fără HTTPS adresa este `https://localhost:9002/callback`. Atunci copiați din bara browserului adresa la care v-a trimis ANAF.

Certificatul digital (tokenul) trebuie să fie în calculatorul de pe care apăsați „Conectez”, nu pe server.

## Copia de siguranță

Sunt două feluri. Faceți-le pe amândouă.

**Arhive din program.** Administrare, „Întreținere BD”, „Salvare / Indexare”, „Start”. O arhivă are contabilitatea unei singure
societăți. Bifați „Salvează datele pentru toate firmele” ca să le faceți pe toate. Arhivele stau în dosarul cu date, în
`salv_bd/`. Ele nu conțin utilizatorii, cheile, setările de rețea și accesul la ANAF.

**Tot dosarul.** Opriți programul, copiați dosarul cu date, porniți programul. Pe Linux:

    sudo systemctl stop libreconta
    sudo tar -czf /root/libreconta-copie.tar.gz -C /var/lib libreconta
    sudo systemctl start libreconta

Pe Windows, ca administrator:

    sc.exe stop LibreConta
    robocopy "C:\Users\UTILIZATOR\AppData\Local\LibreConta" "D:\Copii\LibreConta" /E
    sc.exe start LibreConta

Copia întreagă are parole și chei ale serviciilor. Țineți-o într-un loc închis. Țineți o copie și în alt loc decât serverul.

> [!WARNING]
> Un dosar copiat păstrează pornite transmiterea automată e-Factura și mesajele către alte programe. Dacă îl porniți în alt loc,
> poate transmite de la prima pornire. Opriți-le înainte de copiere, sau porniți copia fără rețea.

Ca să puneți la loc tot dosarul pe Linux:

    sudo systemctl stop libreconta
    sudo mv /var/lib/libreconta /var/lib/libreconta.vechi
    sudo tar -xzf /root/libreconta-copie.tar.gz -C /var/lib
    sudo systemctl start libreconta

## Actualizarea

Programul nu caută singur versiuni noi. Faceți întâi copia întreagă.

Pe Linux, din dosarul arhivei noi:

    sudo systemctl stop libreconta
    sudo install -m 755 libreconta-server /opt/libreconta/libreconta-server
    sudo systemctl start libreconta

Pe Windows:

1. Ca administrator, rulați `sc.exe stop LibreConta`.
2. Închideți fereastra programului, dacă este deschisă.
3. Porniți noul instalator.
4. Ca administrator, rulați `sc.exe start LibreConta`.

Datele mai vechi se aduc la zi când se deschid, după o arhivă a lor. Un program mai vechi nu deschide datele unuia mai nou.

## Ce refuză programul și de ce

| Ce refuză | De ce |
|---|---|
| o cerere din internet fără HTTPS | parolele și salariile ar trece necriptate |
| un nume care nu este scris în setări (în rețeaua firmei merg și adresa IP și numele calculatorului) | o pagină străină își poate îndrepta numele spre serverul dumneavoastră |
| un Admin din internet fără pasul al doilea | o parolă aflată ar da tot |
| alegerea primei parole din internet | primul venit ar putea deveni Admin |
| Let's Encrypt pentru un nume care nu este public, sau fără acceptarea termenilor | certificatul nu poate fi dat |
| un proxy care nu spune că legătura cu browserul este HTTPS | programul nu știe dacă legătura este criptată |
| un proxy care trimite la portul 7340, nu la portul lui, dacă scrie `X-Forwarded-…`, `Forwarded` sau `X-Real-IP` | cine vine prin proxy ar părea că stă la server |
| mesaje către alte programe (webhooks) la o adresă din rețeaua firmei sau de pe server, până bifează un Admin că sunt permise | cine schimbă o adresă ar putea ajunge astfel la routere, imprimante și servicii care au încredere în rețea |
| oprirea programului de pe alt calculator | nimeni de acolo nu l-ar putea porni |

> [!WARNING] > Un tunel sau un proxy care nu scrie niciunul dintre aceste antete (`ssh -R`, `socat`, nginx fără
`proxy_set_header`) nu poate fi > recunoscut. Nu trimiteți nimic din internet la portul 7340.

După trei parole greșite, următoarea încercare așteaptă. Așteptarea crește până la 15 secunde. Când un nume a fost încercat
greșit de multe ori din internet, cine îl scrie într-un browser nou nu este refuzat: cererea așteaptă la rând, cel mult 40
de secunde, apoi parola este verificată. La rând stau cel mult 30 de adrese, fiecare o singură dată. O adresă are 60 de
încercări, apoi încă una la două secunde. Se numără și cele refuzate. La IPv6 din internet, toate adresele unei rețele /48
stau la rând ca una.

Cât timp 30 de adrese din internet încearcă același nume, un browser nou din internet este refuzat pentru acel nume.
Browserele din care ați mai intrat și rețeaua firmei intră.

La intrările cu HTTPS programul ține:

- cel mult 256 de conexiuni de la o adresă. La IPv6, toate adresele unei rețele /48 din internet se numără împreună;
- cel mult 512 conexiuni din internet. Rețeaua firmei, proxy-ul și calculatorul programului au locurile lor, separat;
- o conexiune fără utilizator autentificat încă 60 de secunde după ultimul răspuns, una cu utilizator autentificat 20 de minute.
  Timpul în care programul lucrează la o cerere nu se numără.

Când locurile pentru internet sunt ocupate, o conexiune nouă ia locul uneia fără utilizator autentificat: a celei care tace
de cel mai mult timp, întâi de la adresa care ține cele mai multe locuri.

O cheie API (vedeți [api.md](api.md)) merge de oriunde se ajunge la program și nu cere pasul al doilea. În rețeaua firmei, fără
HTTPS, cheia trece necriptată. O cheie se oprește din Administrare, „Acces API” sau „Asistenți AI”.

## Ce nu a fost încercat

- Let's Encrypt a fost încercat numai cu o autoritate de probă, pe calculatorul nostru, nu cu un domeniu real.
- Programul a fost încercat pe Windows numai sub Wine. Serviciul de Windows și comenzile de Windows din acest ghid nu au fost
  încercate pe un Windows adevărat.
- Nimeni nu a parcurs încă ghidul de la cap la coadă pe un server real.
- Conectarea la ANAF nu a fost încercată cu un certificat real.
- „Declarații ANAF” nu semnează și nu depune când LibreConta rulează ca serviciu: serviciul nu vede tokenul utilizatorului. De
  acolo descărcați PDF-ul, îl semnați și îl depuneți pe site-ul ANAF, apoi scrieți ID-ul primit.
