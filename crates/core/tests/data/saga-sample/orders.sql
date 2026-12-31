/* The same company with variable production: roasted coffee is ground on two orders. Runs after
   company.sql. The tables have only the columns that our reader asks for. No database with such
   orders was seen: that an order stands in COMENZI without a customer (ID_COM = 0), or else in
   PRED_DET itself, and that ID_CP names it, is read from the names of the columns.
   Order 800 takes 100 packs at 2.00 and has the notes 301 (30 packs, validated, 15 kg of beans
   at 3.00) and 302 (not validated, its beans are). Order 810 stands in PRED_DET, with note 311.
   Note 320 names an order that is nowhere. */

ALTER TABLE ARTICOLE ADD PLU INTEGER;
CREATE TABLE COM_M (ID INTEGER, NR VARCHAR(20), "DATA" DATE, COD VARCHAR(16));
CREATE TABLE COMENZI (
    ID INTEGER, ID_COM INTEGER, NR VARCHAR(20), "DATA" DATE, DATA_INCH DATE, COD VARCHAR(16),
    DENUMIRE VARCHAR(100), CANTITATE NUMERIC(14,3), PRET NUMERIC(15,4), VALOARE NUMERIC(15,2),
    EXPLICATIE VARCHAR(100)
);
CREATE TABLE PRED_DET (
    ID INTEGER, ID_UNIC INTEGER, ID_FACTURA INTEGER, ID_COM INTEGER, ID_CP INTEGER,
    NR VARCHAR(20), "DATA" DATE, COD VARCHAR(16), DENUMIRE VARCHAR(100), GESTIUNE VARCHAR(10),
    DEN_GEST VARCHAR(50), CANTITATE NUMERIC(14,3), PRET NUMERIC(15,4), VALOARE NUMERIC(15,2),
    EXPLICATIE VARCHAR(100), IS_DEZMEB SMALLINT, VALIDAT VARCHAR(1)
);
CREATE TABLE BON_DET (
    ID INTEGER, ID_U INTEGER, PK INTEGER, "DATA" DATE, COD VARCHAR(16), DENUMIRE VARCHAR(100),
    GESTIUNE VARCHAR(10), DEN_GEST VARCHAR(50), CANTITATE NUMERIC(14,3), PRET NUMERIC(15,4),
    VALOARE NUMERIC(15,2), IS_PROD SMALLINT, VALIDAT VARCHAR(1)
);
CREATE TABLE SERII (
    SERIE VARCHAR(30), EXPLICATIE VARCHAR(100), COD_ART VARCHAR(16), ID_INTRARE INTEGER,
    ID_IESIRE INTEGER
);
COMMIT;

INSERT INTO CONTURI VALUES ('301', 'Materii prime', 'A', 0, '', 0, 0, 0, 0);
INSERT INTO CONTURI VALUES ('345', 'Produse finite', 'A', 0, '', 0, 0, 0, 0);
INSERT INTO CONTURI VALUES ('601', 'Cheltuieli cu materiile prime', 'A', 0, '', 0, 0, 0, 0);
INSERT INTO CONTURI VALUES ('711', 'Venituri aferente stocurilor de produse', 'B', 0, '', 0, 0, 0, 0);
INSERT INTO CONTURI VALUES ('701', 'Venituri din vânzarea produselor', 'P', 0, '', 0, 0, 0, 0);
INSERT INTO ART_TIP VALUES ('02', 'Materii prime', '301', '', '', '601', '', 1, 1, 0, 0, 0);
INSERT INTO ART_TIP VALUES ('04', 'Produse finite', '345', '', '', '711', '701', 0, 0, 1, 1, 0);
INSERT INTO ARTICOLE (COD, DENUMIRE, UM, TVA, TIP, DEN_TIP, PRET_VANZ, PRET_V_TVA)
VALUES ('00000003', 'Cafea verde', 'KG', 21, '02', 'Materii prime', 0, 0);
INSERT INTO ARTICOLE (COD, DENUMIRE, UM, TVA, TIP, DEN_TIP, PRET_VANZ, PRET_V_TVA)
VALUES ('00000004', 'Cafea măcinată', 'BUC', 21, '04', 'Produse finite', 5, 6.05);

/* The green coffee of before the program: 100 kg at 3.00. */
INSERT INTO MISCARI VALUES (50, 95, 951, '2025-12-31', '00000003', '0001', 100, 3, 0, '');

INSERT INTO COM_M VALUES (700, 'CL1', '2026-02-02', '00001');
/* A line of the order of a customer, with the number that note 320 names: it is not its order. */
INSERT INTO COMENZI VALUES (820, 700, '', NULL, NULL, '00000004', 'Cafea măcinată', 5, 6, 30, '');
INSERT INTO COMENZI VALUES (800, 0, 'C-7', '2026-02-01', NULL, '00000004', 'Cafea măcinată', 100, 2,
    200, 'pentru târg');

INSERT INTO PRED_DET VALUES (301, 301, 0, 0, 800, '1', '2026-02-10', '00000004', 'Cafea măcinată',
    '0002', 'Magazin', 30, 2, 60, '', 0, 'V');
INSERT INTO PRED_DET VALUES (302, 302, 0, 0, 800, '2', '2026-02-20', '00000004', 'Cafea măcinată',
    '0002', 'Magazin', 20, 2, 40, '', 0, '');
INSERT INTO PRED_DET VALUES (810, 810, 0, 0, 0, 'C-8', '2026-02-03', '00000004', 'Cafea măcinată',
    '', '', 50, 2.5, 125, '', 0, '');
INSERT INTO PRED_DET VALUES (311, 311, 0, 0, 810, '3', '2026-02-21', '00000004', 'Cafea măcinată',
    '0002', 'Magazin', 10, 2.5, 25, '', 0, '');
INSERT INTO PRED_DET VALUES (320, 320, 0, 0, 820, '4', '2026-02-22', '00000004', 'Cafea măcinată',
    '0002', 'Magazin', 1, 2, 2, '', 0, '');
INSERT INTO BON_DET VALUES (301, 3011, 1, '2026-02-09', '00000003', 'Cafea verde', '0001',
    'Depozit central', 15, 3, 45, 1, 'V');
INSERT INTO BON_DET VALUES (302, 3021, 1, '2026-02-20', '00000003', 'Cafea verde', '0001',
    'Depozit central', 10, 3, 30, 1, 'V');
INSERT INTO BON_DET VALUES (311, 3111, 1, '2026-02-21', '00000003', 'Cafea verde', '0001',
    'Depozit central', 5, 3, 15, 1, '');
INSERT INTO MISCARI VALUES (51, 301, 3011, '2026-02-09', '00000003', '0001', -15, 3, 45, '');
INSERT INTO MISCARI VALUES (52, 301, 301, '2026-02-10', '00000004', '0002', 30, 2, 0, '');
INSERT INTO MISCARI VALUES (53, 302, 3021, '2026-02-20', '00000003', '0001', -10, 3, 30, '');

/* One of the packs, and a bag of coffee that was bought and sold. The last document is gone. */
INSERT INTO SERII VALUES ('PK-1', 'ambalaj nou', '00000004', 301, 0);
INSERT INTO SERII VALUES ('BG-9', 'sac desfăcut', '00000001', 1011, 1041);
INSERT INTO SERII VALUES ('X-1', '', '00000001', 999, 0);

/* An inventory number as people write them, and two assets that share one. */
UPDATE PVR SET NRINV = 'RM-26/A';
INSERT INTO PVR VALUES (8, '15', 'Cântar', '2.2.9', '2131', '2813', '6811', '2026-02-05', 3000, 60,
    'L', 'IMO2', '0001', 0, 3000, 60, 50);
INSERT INTO PVR VALUES (9, '15', 'Vitrină frigorifică', '3.1.1', '2131', '2813', '6811',
    '2026-02-05', 6000, 60, 'L', 'IMO3', '0002', 0, 6000, 60, 100);
COMMIT;
