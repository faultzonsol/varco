/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// Adapted from:
// https://github.com/mozilla-firefox/firefox/blob/ee102e926521b3e460293b0aea6b54b1a03f6f74/dom/indexedDB/DBSchema.cpp#L78

pub(crate) fn create_tables(conn: &rusqlite::Connection) -> Result<(), rusqlite::Error> {
    const DATABASE: &str = r#"
create table database (
    name    varchar          not null
        primary key,
    origin  varchar          not null,
    version bigint default 0 not null
) WITHOUT ROWID;"#;
    conn.execute(DATABASE, [])?;

    const OBJECT_STORE: &str = r#"
create table object_store (
    id             integer               not null
        primary key autoincrement,
    name           varchar               not null
        unique,
    key_path       varbinary_blob,
    auto_increment integer default FALSE not null
);"#;
    conn.execute(OBJECT_STORE, [])?;

    const OBJECT_DATA: &str = r#"
create table object_data (
    object_store_id integer not null
        references object_store,
    key             blob    not null,
    data            blob    not null,
    constraint "pk-object_data"
        primary key (object_store_id, key)
) WITHOUT ROWID;"#;
    conn.execute(OBJECT_DATA, [])?;

    const OBJECT_STORE_INDEX: &str = r#"
create table object_store_index (
    id                integer        not null
    primary key autoincrement,
    object_store_id   integer        not null
    references object_store,
    name              varchar        not null,
    key_path          varbinary_blob not null,
    unique_index      boolean        not null,
    multi_entry_index boolean        not null,
    unique(object_store_id, name)
);"#;
    conn.execute(OBJECT_STORE_INDEX, [])?;

    create_index_tables(conn)
}

// local patch: a database made before index records were kept has the same two
// tables, always empty and with other names for the columns. They are made again, and its
// indexes are filled when a page next opens their object store.
pub(crate) fn update_tables(conn: &rusqlite::Connection) -> Result<(), rusqlite::Error> {
    if conn.table_exists(None, "index_to_fill")? {
        return Ok(());
    }
    let transaction = conn.unchecked_transaction()?;
    transaction.execute_batch(
        "DROP TABLE IF EXISTS index_data; DROP TABLE IF EXISTS unique_index_data;",
    )?;
    create_index_tables(&transaction)?;
    transaction.execute(
        "INSERT INTO index_to_fill (index_id) SELECT id FROM object_store_index",
        [],
    )?;
    transaction.commit()
}

fn create_index_tables(conn: &rusqlite::Connection) -> Result<(), rusqlite::Error> {
    // local patch: the indexes whose records are still to be made.
    const INDEX_TO_FILL: &str = r#"
create table index_to_fill (
    index_id integer not null primary key
        references object_store_index on delete cascade
);"#;
    conn.execute(INDEX_TO_FILL, [])?;

    const INDEX_DATA: &str = r#"
create table index_data (
    index_id        integer not null
        references object_store_index,
    key             blob    not null,
    object_store_id integer not null,
    object_key      blob    not null,
    constraint "pk-index_data"
        primary key (index_id, key, object_key),
    foreign key (object_store_id, object_key)
        references object_data (object_store_id, key)
) WITHOUT ROWID;"#;
    conn.execute(INDEX_DATA, [])?;

    const INDEX_DATA_OBJECT_KEY_INDEX: &str = r#"
create index index_data_object_key_index
    on index_data (object_store_id, object_key);"#;
    conn.execute(INDEX_DATA_OBJECT_KEY_INDEX, [])?;

    const UNIQUE_INDEX_DATA: &str = r#"
create table unique_index_data (
    index_id        integer not null
        references object_store_index,
    key             blob    not null,
    object_store_id integer not null,
    object_key      blob    not null,
    constraint "pk-unique_index_data"
        primary key (index_id, key),
    foreign key (object_store_id, object_key)
        references object_data (object_store_id, key)
) WITHOUT ROWID;"#;
    conn.execute(UNIQUE_INDEX_DATA, [])?;

    const UNIQUE_INDEX_DATA_OBJECT_KEY_INDEX: &str = r#"
create index unique_index_data_object_key_index
    on unique_index_data (object_store_id, object_key);"#;
    conn.execute(UNIQUE_INDEX_DATA_OBJECT_KEY_INDEX, [])?;
    Ok(())
}
