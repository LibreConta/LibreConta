-- The penalty of a contract is computed on what is unpaid with VAT, or without it, as the
-- contract says.
ALTER TABLE contract_type ADD COLUMN penalty_net INTEGER NOT NULL DEFAULT 0
    CHECK (penalty_net IN (0, 1));

-- The entries of the penalties that were booked, so that none is booked twice.
CREATE TABLE installment_penalty (
    entry       INTEGER PRIMARY KEY REFERENCES entry (id) ON DELETE CASCADE,
    installment INTEGER NOT NULL REFERENCES installment (id) ON DELETE CASCADE
) STRICT;

CREATE INDEX installment_penalty_of ON installment_penalty (installment);
