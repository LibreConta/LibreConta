-- What the online services add to the books. The credentials of those services are not here:
-- they are in a file of the data folder (see online_store.rs).

-- The last check of a partner at the register of VAT payers of ANAF.
CREATE TABLE partner_check (
    partner  INTEGER PRIMARY KEY REFERENCES partner (id) ON DELETE CASCADE,
    date     TEXT NOT NULL,
    -- The tax code that was sent, digits only.
    code     INTEGER NOT NULL,
    known    INTEGER NOT NULL CHECK (known IN (0, 1)),
    vat      INTEGER NOT NULL CHECK (vat IN (0, 1)),
    cash_vat INTEGER NOT NULL CHECK (cash_vat IN (0, 1)),
    inactive INTEGER NOT NULL CHECK (inactive IN (0, 1)),
    efactura INTEGER NOT NULL CHECK (efactura IN (0, 1))
) STRICT;

-- The orders of the online shops that became sales, so that each is taken once.
CREATE TABLE shop_order (
    platform TEXT NOT NULL,
    order_id TEXT NOT NULL,
    document INTEGER NOT NULL REFERENCES document (id) ON DELETE CASCADE,
    PRIMARY KEY (platform, order_id)
) STRICT;

-- The payment link of a sale, made with a payment provider.
CREATE TABLE payment_link (
    document INTEGER PRIMARY KEY REFERENCES document (id) ON DELETE CASCADE,
    provider TEXT NOT NULL CHECK (provider IN ('euplatesc', 'netopia')),
    url      TEXT NOT NULL,
    amount   INTEGER NOT NULL,
    currency TEXT NOT NULL CHECK (length(currency) = 3),
    created  TEXT NOT NULL
) STRICT;
