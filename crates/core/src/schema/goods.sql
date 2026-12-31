-- Stock, production, items and their reports.

-- What an item has besides its own row: whether it is followed by lot, and the product code
-- of declaration 394 for a reverse charge.
CREATE TABLE item_flag (
    item      INTEGER PRIMARY KEY REFERENCES item (id) ON DELETE CASCADE,
    lots      INTEGER NOT NULL CHECK (lots IN (0, 1)),
    d394_code TEXT NOT NULL
) STRICT;

-- A lot or guarantee batch of one item, with its expiry when it has one.
CREATE TABLE lot (
    id     INTEGER PRIMARY KEY AUTOINCREMENT,
    item   INTEGER NOT NULL REFERENCES item (id) ON DELETE CASCADE,
    code   TEXT NOT NULL,
    expiry TEXT,
    UNIQUE (item, code)
) STRICT;

-- The lot that a line brings in or takes out.
CREATE TABLE line_lot (
    line INTEGER PRIMARY KEY REFERENCES document_line (id) ON DELETE CASCADE,
    lot  INTEGER NOT NULL REFERENCES lot (id)
) STRICT;

CREATE TABLE stock_line_lot (
    line INTEGER PRIMARY KEY REFERENCES stock_line (id) ON DELETE CASCADE,
    lot  INTEGER NOT NULL REFERENCES lot (id)
) STRICT;

-- The lot of the product of a production.
CREATE TABLE stock_doc_lot (
    doc INTEGER PRIMARY KEY REFERENCES stock_doc (id) ON DELETE CASCADE,
    lot INTEGER NOT NULL REFERENCES lot (id)
) STRICT;

-- With manual discharge, the receipt that an issue line takes its pieces from.
CREATE TABLE line_pick (
    line    INTEGER PRIMARY KEY REFERENCES document_line (id) ON DELETE CASCADE,
    receipt TEXT NOT NULL
) STRICT;

CREATE TABLE stock_line_pick (
    line    INTEGER PRIMARY KEY REFERENCES stock_line (id) ON DELETE CASCADE,
    receipt TEXT NOT NULL
) STRICT;

-- A production note that the validation of a sale made. The sale cannot go while it stays.
CREATE TABLE sale_production (
    doc      INTEGER PRIMARY KEY REFERENCES stock_doc (id) ON DELETE CASCADE,
    document INTEGER NOT NULL REFERENCES document (id)
) STRICT;

CREATE INDEX sale_production_document ON sale_production (document);

-- The quantity of product that a recipe is written for, when it is not one piece.
CREATE TABLE recipe_report (
    item     INTEGER PRIMARY KEY REFERENCES item (id) ON DELETE CASCADE,
    quantity INTEGER NOT NULL CHECK (quantity > 0)
) STRICT;

-- The warehouse from which a component is taken.
CREATE TABLE recipe_place (
    item      INTEGER NOT NULL REFERENCES item (id) ON DELETE CASCADE,
    component INTEGER NOT NULL REFERENCES item (id),
    warehouse INTEGER NOT NULL REFERENCES warehouse (id),
    PRIMARY KEY (item, component)
) STRICT, WITHOUT ROWID;

-- What a recipe takes instead of a component that is out of stock.
CREATE TABLE recipe_alternative (
    item        INTEGER NOT NULL REFERENCES item (id) ON DELETE CASCADE,
    component   INTEGER NOT NULL REFERENCES item (id),
    alternative INTEGER NOT NULL REFERENCES item (id),
    quantity    INTEGER NOT NULL CHECK (quantity > 0),
    warehouse   INTEGER REFERENCES warehouse (id),
    PRIMARY KEY (item, component, alternative)
) STRICT, WITHOUT ROWID;

-- A production whose consumption is validated apart from its product.
CREATE TABLE production_long (
    doc INTEGER PRIMARY KEY REFERENCES stock_doc (id) ON DELETE CASCADE
) STRICT;

-- The day of a consumption line of such a production, and whether it is validated.
CREATE TABLE production_line (
    line      INTEGER PRIMARY KEY REFERENCES stock_line (id) ON DELETE CASCADE,
    date      TEXT NOT NULL,
    validated INTEGER NOT NULL CHECK (validated IN (0, 1))
) STRICT;

-- Labour, depreciation and other costs of a production that take nothing from stock.
CREATE TABLE production_cost (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    doc       INTEGER NOT NULL REFERENCES stock_doc (id) ON DELETE CASCADE,
    date      TEXT NOT NULL,
    name      TEXT NOT NULL,
    value     INTEGER NOT NULL CHECK (value > 0),
    validated INTEGER NOT NULL CHECK (validated IN (0, 1))
) STRICT;

CREATE INDEX production_cost_doc ON production_cost (doc);

-- The kind of a stocktaking that is not a standard one.
CREATE TABLE count_type (
    doc  INTEGER PRIMARY KEY REFERENCES stock_doc (id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('to_payer', 'to_non_payer', 'intermittent'))
) STRICT;

-- The price at which the books carried a counted article when its line was made, and the
-- sale price counted in a warehouse kept at sale price.
CREATE TABLE count_price (
    line       INTEGER PRIMARY KEY REFERENCES stock_line (id) ON DELETE CASCADE,
    book_price INTEGER,
    sale_price INTEGER
) STRICT;

-- A new entry value for the pieces that a transfer brings.
CREATE TABLE transfer_price (
    line  INTEGER PRIMARY KEY REFERENCES stock_line (id) ON DELETE CASCADE,
    price INTEGER NOT NULL CHECK (price >= 0),
    value INTEGER NOT NULL CHECK (value >= 0)
) STRICT;

CREATE TABLE line_project (
    line    INTEGER PRIMARY KEY REFERENCES document_line (id) ON DELETE CASCADE,
    project INTEGER NOT NULL REFERENCES grp (id)
) STRICT;

CREATE TABLE stock_line_project (
    line    INTEGER PRIMARY KEY REFERENCES stock_line (id) ON DELETE CASCADE,
    project INTEGER NOT NULL REFERENCES grp (id)
) STRICT;

-- The serial numbers of what a production made.
CREATE TABLE stock_doc_serial (
    doc    INTEGER NOT NULL REFERENCES stock_doc (id) ON DELETE CASCADE,
    serial TEXT NOT NULL,
    PRIMARY KEY (doc, serial)
) STRICT, WITHOUT ROWID;

-- Pictures that the printouts show, such as the header of the labels.
CREATE TABLE goods_image (
    name TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('image/png', 'image/jpeg')),
    data BLOB NOT NULL
) STRICT;
