-- Purchases, sales, partners, cash and bank.

-- What a document shows or remembers beside its header.
CREATE TABLE sale_extra (
    document      INTEGER PRIMARY KEY REFERENCES document (id) ON DELETE CASCADE,
    -- The number of receipts behind a type B document.
    receipts      INTEGER NOT NULL DEFAULT 0 CHECK (receipts >= 0),
    -- The rate for items whose sale price is in foreign currency.
    ref_rate      INTEGER CHECK (ref_rate > 0),
    -- A command file for the cash register was made.
    receipt_made  INTEGER NOT NULL DEFAULT 0 CHECK (receipt_made IN (0, 1)),
    -- A mail draft was made.
    mailed        INTEGER NOT NULL DEFAULT 0 CHECK (mailed IN (0, 1))
) STRICT;

-- The invoice that a negative one takes back. `amount` is settled at validation.
CREATE TABLE storno_link (
    document INTEGER NOT NULL REFERENCES document (id) ON DELETE CASCADE,
    original INTEGER NOT NULL REFERENCES document (id) ON DELETE CASCADE,
    amount   INTEGER NOT NULL CHECK (amount >= 0),
    PRIMARY KEY (document, original),
    CHECK (document <> original)
) STRICT, WITHOUT ROWID;

-- The VAT that a customs tariff position gives, shared by its lines instead of the
-- computed one.
CREATE TABLE tariff_vat (
    position INTEGER PRIMARY KEY REFERENCES tariff_position (id) ON DELETE CASCADE,
    vat      INTEGER NOT NULL CHECK (vat >= 0)
) STRICT;

-- The part of a delivery note's revaluation that an invoice line takes back.
CREATE TABLE note_revaluation (
    line   INTEGER PRIMARY KEY REFERENCES document_line (id) ON DELETE CASCADE,
    amount INTEGER NOT NULL
) STRICT;

-- A payment whose cash VAT waits for the bank: a cheque or a note paid the invoice, and the
-- tax becomes due when the bank pays it (HG 1/2016, title VII, pct. 26).
CREATE TABLE payment_deferred (
    payment INTEGER PRIMARY KEY REFERENCES payment (id) ON DELETE CASCADE
) STRICT;

-- The pair of payments that a bank settlement made for one such invoice: `back` takes a part
-- of the waiting payment back, `paid` pays it again on the day of the bank, with its VAT.
CREATE TABLE instrument_vat (
    settlement INTEGER NOT NULL REFERENCES entry (id),
    back       INTEGER NOT NULL REFERENCES payment (id) ON DELETE CASCADE,
    paid       INTEGER PRIMARY KEY REFERENCES payment (id) ON DELETE CASCADE
) STRICT;

CREATE INDEX instrument_vat_settlement ON instrument_vat (settlement);

-- The lei of a line in currency, typed over the computed ones. They hold while the rates of
-- the document stay the ones at which they were typed.
CREATE TABLE line_fx_lei (
    line           INTEGER PRIMARY KEY REFERENCES document_line (id) ON DELETE CASCADE,
    rate           INTEGER NOT NULL,
    reception_rate INTEGER NOT NULL,
    value          INTEGER,
    vat            INTEGER
) STRICT;

-- The excise that a sale in lei contains, and how it is booked. It is part of the prices:
-- it adds nothing to the total or to the VAT base (Codul fiscal art. 286 alin. (4) lit. a)).
CREATE TABLE sale_excise (
    document INTEGER PRIMARY KEY REFERENCES document (id) ON DELETE CASCADE,
    -- Empty while only the amount is known, as from an imported file: nothing is booked.
    debit    TEXT NOT NULL,
    credit   TEXT NOT NULL,
    amount   INTEGER NOT NULL CHECK (amount <> 0)
) STRICT;

-- A transport invoice typed inside a purchase: a document of its own that is booked with
-- the purchase and stays out of the list of purchases.
CREATE TABLE associated_document (
    document INTEGER PRIMARY KEY REFERENCES document (id) ON DELETE CASCADE,
    goods    INTEGER NOT NULL REFERENCES document (id),
    CHECK (document <> goods)
) STRICT;

CREATE INDEX associated_document_goods ON associated_document (goods);

-- What an order line says beyond what it orders; an invoice made from the order takes it.
CREATE TABLE order_line_tag (
    line       INTEGER PRIMARY KEY REFERENCES order_line (id) ON DELETE CASCADE,
    warehouse  INTEGER REFERENCES warehouse (id) ON DELETE SET NULL,
    activity   INTEGER REFERENCES grp (id) ON DELETE SET NULL,
    notes      TEXT NOT NULL,
    sale_price INTEGER CHECK (sale_price >= 0)
) STRICT;
