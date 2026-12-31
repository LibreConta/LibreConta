-- Tax returns, their fields and what was filed.

-- The expense booked with a per diem payment goes with the payment.
CREATE TABLE per_diem_expense (
    payment INTEGER NOT NULL REFERENCES entry (id) ON DELETE CASCADE,
    entry   INTEGER NOT NULL REFERENCES entry (id) ON DELETE CASCADE,
    PRIMARY KEY (payment, entry)
) STRICT, WITHOUT ROWID;

CREATE TRIGGER per_diem_expense_gone AFTER DELETE ON per_diem_expense
BEGIN
    DELETE FROM entry WHERE id = old.entry;
END;

-- The activity of an entry typed by hand.
CREATE TABLE rest_entry_activity (
    entry    INTEGER PRIMARY KEY REFERENCES entry (id) ON DELETE CASCADE,
    activity INTEGER NOT NULL REFERENCES grp (id)
) STRICT;
