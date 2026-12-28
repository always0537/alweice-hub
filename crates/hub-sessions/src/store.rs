use std::path::Path;

use hub_base::store::{StoreError, open_partial};
use rusqlite::Connection;

pub(crate) fn open(data_dir: &Path) -> Result<Connection, StoreError> {
    let migrations = [
        hub_base::store::MIGRATIONS,
        hub_files::MIGRATIONS,
        hub_folders::MIGRATIONS,
        crate::MIGRATIONS,
    ]
    .concat();
    open_partial(data_dir, &migrations)
}
