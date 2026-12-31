//! Fixed assets from an old Excel workbook: the sheet is read and taken as a table.

use crate::ledger::{Actor, Ledger};
use crate::people_import::Imported;
use crate::{Result, sheet};

impl Ledger {
    /// The first sheet of an XLS file, with the columns of `import_assets`.
    pub fn import_assets_xls(&mut self, actor: &Actor, file: &[u8]) -> Result<Imported> {
        let mut text = String::new();
        for row in sheet::xls(file)? {
            let cells: Vec<String> = row
                .iter()
                .map(|cell| format!("\"{}\"", cell.replace('"', "\"\"")))
                .collect();
            text.push_str(&cells.join(";"));
            text.push('\n');
        }
        self.import_assets(actor, &text)
    }
}
