-- A production note with negative quantities, which gives back what `note` consumed for a
-- sale that is now taken back.
CREATE TABLE sale_return (
    doc  INTEGER PRIMARY KEY REFERENCES stock_doc (id) ON DELETE CASCADE,
    note INTEGER NOT NULL REFERENCES stock_doc (id) ON DELETE CASCADE
) STRICT;

CREATE INDEX sale_return_note ON sale_return (note);
