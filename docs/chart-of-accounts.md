# Planul de conturi

`crates/core/data/chart-omfp-1802.tsv` are 584 de conturi: cele 576 din planul de conturi general
(OMFP 1802/2014, capitolul 14, punctul 594), consolidat la 13 octombrie 2026, și 8 pe care le adaugă programul de
referință.

- Sursa listei: rubinian.com/pcg, luată la 26 decembrie 2026.
- Verificare: legislatie.just.ro, documentul 250772. Pagina a dat o consolidare mai veche. Toate conturile care sunt în
  amândouă au aceeași funcțiune (A, P sau A/P).
- Neacoperite de această verificare, pentru că au fost adăugate mai târziu: 1496, 4315, 4417, 463, 467, 6052, 6053,
  6058, 6121, 6122, 6123, 616, 617, 618, 6351, 6461, 6462, 694, 697, 794. De verificat în Monitorul Oficial înainte
  de o lansare.

## Față de programul de referință

Programul de referință vine cu 583 de conturi. Comparația s-a făcut pe lista pe care o exportă.

- Adăugate din el: 4428.M, 4428.TI, 4428.TP, 461.SGR, 5126, 5127, 6651, 999. Denumirile sunt cuvintele noastre.
  **De verificat 6651 în Monitorul Oficial**: lista sursă are 6652, 7651 și 7652, dar nu și 6651.
- Numai aici: 6351, care este în lista sursă.
- Trecute la tipul lui: 441, 512, 5121 și 5124 la B; 712 la P; 891, 892, 903, 921, 922, 923, 924, 925, 931 și 933 la A.
  Tipul hotărăște pe ce parte se arată un sold contrar, așa că un descoperit pe 5121 apare la credit.
- **Lăsate altfel, intenționat:** 4661 (datorii din operațiuni de fiducie) rămâne P și 4662 (creanțe din operațiuni de
  fiducie) rămâne A, ca în ordin. Programul de referință le are invers, ceea ce pare o greșeală.

## Funcțiuni deduse

Ordinul nu dă funcțiunea pentru 265 de simboluri, cele mai multe din clasele 6 și 7. Ele urmează regula lui generală
(punctul 593): cheltuielile sunt A, veniturile sunt P. Conturile rectificative 609 și 709 sunt invers, 711 și 712 sunt
bifuncționale (712 este acum P, ca în programul de referință), iar un cont de gradul 1 ia funcțiunea comună a conturilor
lui de gradul 2. Clasele 8 și 9 sunt bifuncționale, în afară de cele de mai sus. Un contabil ar trebui să le confirme.

101 103 104 106 108 109 117 141 149 151 161 162 166 168 169 207 2111 2112 213 267 269 280 281 290 291 293 296 302 392 394 395 409 411 428 431 4318 437 438 441 4417 442 445 448 451 453 4531 455 458 466 467 475 490 508 509 511 512 518 519 531 532 541 601 602 6021 6022 6023 6024 6025 6026 6028 603 604 605 6051 6052 6053 6058 606 607 608 609 611 612 6121 6122 6123 613 614 615 616 617 618 621 622 623 6231 6232 624 625 626 627 628 635 6351 641 642 6421 6422 643 644 645 6451 6452 6453 6455 6456 6457 6458 646 6461 6462 651 6511 6512 6513 652 654 655 658 6581 6582 6583 6584 6586 6587 6588 663 664 6641 6642 665 6652 666 667 668 681 6811 6812 6813 6814 6817 6818 686 6861 6863 6864 6865 6868 691 694 695 697 698 701 7015 7017 7018 702 703 704 705 706 707 708 709 711 712 721 722 725 741 7411 7412 7413 7414 7415 7416 7417 7418 7419 751 7511 7512 7513 754 755 758 7581 7582 7583 7584 7586 7588 761 7611 7612 7613 7615 762 764 7641 7642 765 7651 7652 766 767 768 781 7812 7813 7814 7815 7818 786 7863 7864 7865 794 801 8011 8018 802 8021 8028 803 8031 8032 8033 8034 8035 8036 8037 8038 8039 804 805 8051 8052 806 807 808 809 891 892 901 902 903 921 922 923 924 925 931 933
