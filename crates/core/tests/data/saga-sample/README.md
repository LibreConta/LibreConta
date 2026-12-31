# The sample company

`../saga-sample.zip` holds one company in Firebird 3 files, laid out as SAGA C 3.0 lays them:
`config.fdb` and `0001/cont_baza.fdb`. All data is invented. The test `saga_sample.rs` takes it
over, so a fresh checkout tests the takeover.

It is not a copy of a database of SAGA C. `config.sql` and `company.sql` are written by hand,
with tables and columns that our reader asks for. They have no procedures and no triggers.

## Make it again

Needs Firebird 3 (`isql-fb`) and Python 3. Run in this folder:

```sh
work=$(mktemp -d) && mkdir "$work/0001"
build() {
    { echo "CREATE DATABASE '$2' PAGE_SIZE 8192 DEFAULT CHARACTER SET WIN1250;"; cat "$1"; } |
        LC_ALL=C.UTF-8 isql-fb -q -bail -user SYSDBA -ch UTF8
}
build config.sql "$work/config.fdb"
build company.sql "$work/0001/cont_baza.fdb"
python3 - "$work" <<'END'
import sys, zipfile
with zipfile.ZipFile("../saga-sample.zip", "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
    for name in ["config.fdb", "0001/cont_baza.fdb"]:
        z.write(f"{sys.argv[1]}/{name}", name)
    z.write("README.md")
END
```

Keep `LC_ALL`: in the `C` locale `isql` drops the Romanian letters. With Firebird in a container,
set it there (`docker exec -e LC_ALL=C.UTF-8`), make the two files and copy them out with
`docker cp`.

Our reader takes files of Firebird 3. Where version 4 is installed beside it, as in Debian 13, run
`isql-fb` of `/usr/lib/x86_64-linux-gnu/firebird/3.0/bin` with `FIREBIRD` set to the folder above it.

`../saga-lots.zip` is the same company with lots: `build` takes `company.sql` followed by
`lots.sql` for its `cont_baza.fdb`, and the zip holds the two files alone.
`../saga-payroll.zip` is made the same way with `payroll.sql`: timesheets, own types of hours and
rights, bonuses, a day labourer and a continued certificate.

`../saga-orders.zip` is made the same way from `company.sql` and `orders.sql`: production orders with
their notes, serial numbers with explanations and inventory numbers that are not whole numbers.

The numbers in `saga_sample.rs` are worked out by hand from `company.sql`. Change both together.
