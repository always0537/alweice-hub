//! An installed Hub's database keeps upgrading: the upgrades of 0.18.0 never change.
//!
//! The hashes come from the tag, in Git Bash (a Windows checkout has CR LF):
//! `for f in $(git ls-tree --name-only v0.18.0 crates/hub-core/migrations/); do git show v0.18.0:$f | sha256sum; done`

use rusqlite::types::Value;
use sha2::{Digest, Sha256};

use super::*;

const SHA256_OF_0_18_0: [&str; 29] = [
    "e2aed3b3dfe3800c1bb969428ce798d0ec2d764101c3ae92fe7e681be62eefe2",
    "93547d2f754ec0a101a86e7d0b358459a1e49abc9d549734015a0a64f583032e",
    "fdccfc4da457b563e9d312c5a77e964bc73db6b2826b5307ddb9657ecbef2a22",
    "175b3981c3530aeede27707a669adbb4d9c7f3da7e8d138a3dc3ac104c96c073",
    "29716e46852db65838c5601f81040124203e8437024d9ee096fffe094adc7674",
    "f9522ebffddb290f4d284a5d31517753f697989b896c54f1d03672e3a41dbf9a",
    "27bd40fb9db746d77b2af698b4e58b67f6132595af2140bf2573466c349c8225",
    "75afa78a2b362027158d06de2a1d91aea4169a98f59c567d8a30ae79c25f29da",
    "6846d0f7df5094657e2c0bbb31d459dd7163b99f1289017c7a13c276b7e083da",
    "2630b4e03b6c18c455c625cc2bc31bd898a8dd81c6d2b3cef5970f76cdde54c4",
    "70498d5eceded1966b2b879220a291b01e8a0f455a628a5dd666161cab4463ef",
    "b2e79228f476b42e7252e55094a1ecc873b1f6d045176696f121a9479e1b6d41",
    "66ba0d9763a9e925e00d615b733cf2b9836ccc52d86d6a62166670f290be7090",
    "4f4ebf8a3f6939c3f5999056a0c3fef4f5baffee939cd564a0b7f15434a74636",
    "b1dd952778f0eb0fc2befc0b618cc74b399e78c043569b795180cb08ab1ca5d3",
    "152efd2bbbcd82c030ec8c06e06384ce6e4c633073c51205e509e13ca37128fc",
    "59866e50085a441a32d0303139ccae2902bc892d200423665c7801f276b2811d",
    "5573723ef52ab2c366d626e761837e92611baca629ce9d246aa777b6c51427df",
    "5588e256043f4d826f3fa9e2be554d608a07373a29d4ee84d2c948af25612a0d",
    "5058cffbb63e25912c27cb34d10cea047948e83e70bfe7b0adde58930b7e2f02",
    "08b367874f39afdd658b5d1cef0f5460027a85f1cae5baa05ba28f904e9aa715",
    "367a1ef97af67fd1d2f295f4b049117c650792d3f23c9a08966a6728aa627366",
    "3af79174e453dc31d9be6aa1c71bfe548118da3a389fa06f8e7287ac88452f18",
    "6c12410f339a30de69e733c9bf4e6d86cf19ce18175bb0d08f2163ce7f670673",
    "4ce60c4e3e89bf66a5927cc2750fe898b108e3680e490ed6e9380da8e658bed0",
    "e287baa6cd3fae14d99876b2b7b55f73755deaa726f0a0b4a9b01693af7d3975",
    "e382e448a9db3dc98bf5eb371bee3ae831ad4bb95ae10440c1d088a0693d0b83",
    "9e2c9705595629918f54134421b4e739fab9bbf5c92ce0cff0b8ddc8132a9255",
    "d911261d602f1de48ea9b19306f0d13b34acffdeef4d6581644beb2604694bbd",
];

#[test]
fn the_first_29_migrations_are_those_of_0_18_0() {
    let all = all_migrations();
    assert!(all.len() >= SHA256_OF_0_18_0.len());
    for (i, (migration, expected)) in all.iter().zip(SHA256_OF_0_18_0).enumerate() {
        assert_eq!(migration.number as usize, i + 1);
        let sql = migration.sql.replace("\r\n", "\n");
        let hash: String = Sha256::digest(sql.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(hash, expected, "migration {}", migration.number);
    }
}

/// Every table but `schema_version`, with the names of its columns.
fn tables(conn: &Connection) -> Vec<(String, Vec<String>)> {
    let names = |sql: &str, of: &[&str]| -> Vec<String> {
        let mut stmt = conn.prepare(sql).unwrap();
        let names = stmt.query_map(rusqlite::params_from_iter(of), |r| r.get(0));
        names.unwrap().map(Result::unwrap).collect()
    };
    let tables = names(
        "SELECT name FROM sqlite_master
         WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name <> 'schema_version'
         ORDER BY name",
        &[],
    );
    let columns = "SELECT name FROM pragma_table_info(?1) ORDER BY cid";
    let with_columns = |table: String| {
        let columns = names(columns, &[&table]);
        (table, columns)
    };
    tables.into_iter().map(with_columns).collect()
}

/// The rows of each of `tables` as text, with these columns only.
fn rows(conn: &Connection, tables: &[(String, Vec<String>)]) -> Vec<Vec<String>> {
    let rows_of = |(table, columns): &(String, Vec<String>)| {
        let names = columns.join(", ");
        let mut stmt = conn
            .prepare(&format!("SELECT {names} FROM {table} ORDER BY rowid"))
            .unwrap();
        stmt.query_map([], |r| {
            let row: Result<Vec<Value>, _> = (0..columns.len()).map(|i| r.get(i)).collect();
            Ok(format!("{:?}", row?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
    };
    tables.iter().map(rows_of).collect()
}

/// A new folder with the database of 0.18.0.
fn folder_of_0_18_0() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let fixture = include_bytes!("../../tests/fixtures/hub-0.18.0/hub.db");
    std::fs::write(dir.path().join(DB_FILE), fixture).unwrap();
    dir
}

#[test]
fn a_database_from_0_18_0_opens_with_its_data() {
    let dir = folder_of_0_18_0();
    let old = Connection::open(dir.path().join(DB_FILE)).unwrap();
    assert_eq!(version(&old).unwrap(), 29);
    let tables = tables(&old);
    let rows_before = rows(&old, &tables);
    let filled = tables.iter().zip(&rows_before);
    let empty: Vec<_> = filled.filter(|(_, rows)| rows.is_empty()).collect();
    assert!(empty.is_empty(), "the fixture has no rows in {empty:?}");
    let id_before = hub_id(&old).unwrap();
    assert!(id_before.is_some());
    drop(old);

    let conn = open(dir.path()).unwrap();
    assert_eq!(version(&conn).unwrap(), all_migrations().len());
    let rows_after = rows(&conn, &tables);
    for (((table, _), before), after) in tables.iter().zip(&rows_before).zip(&rows_after) {
        assert_eq!(after, before, "{table}");
    }
    assert_eq!(hub_id(&conn).unwrap(), id_before);
}

#[test]
fn every_marketplace_from_0_18_0_updates_itself() {
    let dir = folder_of_0_18_0();
    let conn = open(dir.path()).unwrap();
    let count = |sql: &str| -> i64 { conn.query_row(sql, [], |r| r.get(0)).unwrap() };
    let all = count("SELECT count(*) FROM plugin_marketplaces");
    assert!(all > 0);
    let as_new = "SELECT count(*) FROM plugin_marketplaces
                  WHERE auto_update = 1 AND failing_since IS NULL AND told = '[]'";
    assert_eq!(count(as_new), all);
    assert_eq!(count("SELECT count(*) FROM plugin_auto"), 0);
}
