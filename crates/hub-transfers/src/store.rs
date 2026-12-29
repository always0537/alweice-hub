use std::path::Path;

use hub_base::store::{StoreError, open_partial};
use rusqlite::Connection;

pub(crate) use hub_base::store::{DB_FILE, write_elsewhere};

pub(crate) fn open(data_dir: &Path) -> Result<Connection, StoreError> {
    open_partial(data_dir, &crate::testing::migrations())
}
