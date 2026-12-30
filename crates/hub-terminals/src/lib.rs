mod db;
pub mod screen;

use hub_base::store::Migration;

pub const MIGRATIONS: &[Migration] = &[Migration {
    number: 36,
    sql: include_str!("../migrations/0036_terminals.sql"),
}];
