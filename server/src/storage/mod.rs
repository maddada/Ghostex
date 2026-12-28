//! gxserver SQLite storage, split by concern. Every submodule is glob re-exported here,
//! so `crate::storage::*` paths are unchanged.

use std::{fs, path::Path, time::Duration};

use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

use crate::{
    config::write_default_config_if_missing,
    constants::GXSERVER_MIGRATION_IDS,
    paths::GxserverPaths,
    protocol::{
        LegacyMacosLogsImportStatus, LegacyMacosStateImportStatus, MigrationStateImports,
        MigrationStatus,
    },
};

mod maintenance;

pub use maintenance::{
    hold_gxserver_database_open, needs_reclaim_free_database_pages, reclaim_free_database_pages,
};

mod fair_busy;
pub(crate) mod kept_rows;
mod legacy_backfill;
mod pool;
mod schema_migrations;
mod setup;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use fair_busy::{holds_turn, took_turn};
pub(crate) use fair_busy::{
    is_off_worker, release_current_thread as release_fair_busy_turn, set_off_worker,
};
use legacy_backfill::*;
pub use pool::GxserverDatabase;
use pool::{borrow_gxserver_database, open_unpooled_gxserver_database};
pub use schema_migrations::*;
pub use setup::*;
