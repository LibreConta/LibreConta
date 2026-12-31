-- What declaration 112 needs of a payroll line, kept with the line so that a later change
-- of the employee does not change what was computed.
CREATE TABLE payroll_declared (
    payroll       INTEGER NOT NULL,
    employee      INTEGER NOT NULL,
    -- Why no income tax is due, with the base and the tax that are left out.
    exemption     TEXT NOT NULL CHECK (exemption IN ('', 'disability', 'research')),
    exempt_base   INTEGER NOT NULL,
    exempt_tax    INTEGER NOT NULL,
    -- The beneficiary of the redirected tax.
    redirect_code TEXT NOT NULL,
    -- The tax code of the secondary office, set at validation.
    office_code   TEXT NOT NULL,
    -- The minimum base that CAS and CASS are topped up to; zero when nothing is added.
    cas_floor     INTEGER NOT NULL,
    cass_floor    INTEGER NOT NULL,
    PRIMARY KEY (payroll, employee),
    FOREIGN KEY (payroll, employee) REFERENCES payroll_line ON DELETE CASCADE
) STRICT;
