// SPDX-License-Identifier: Apache-2.0
//! The FleetCraft core: what there is, where, how it is doing and who may do what. PostgreSQL behind, REST and MCP in front.
#![allow(clippy::type_complexity)] // Rows of the database are read as tuples.
pub mod app;
pub mod ask;
pub mod auth;
pub mod battery;
pub mod change;
pub mod error;
pub mod ingest;
pub mod mcp;
pub mod metrics;
pub mod next;
pub mod page;
pub mod rest;

use sqlx::postgres::{PgConnectOptions, PgPool, PgPoolOptions};

/// Connects, with everything of FleetCraft in a schema of its own. The schema is made if it is not there.
pub async fn connect(url: &str, schema: &str) -> Result<PgPool, Box<dyn std::error::Error>> {
    if schema.is_empty() || !schema.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') {
        return Err("the schema's name may have a-z, 0-9 and _".into());
    }
    let options: PgConnectOptions = url.parse()?;
    let db = PgPoolOptions::new().max_connections(8).connect_with(options.options([("search_path", schema)])).await?;
    let there: bool = sqlx::query_scalar("select exists (select from pg_namespace where nspname = $1)").bind(schema).fetch_one(&db).await?;
    if !there {
        // The name was checked above: it cannot hold anything but a name.
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!("create schema {schema}"))).execute(&db).await?;
    }
    Ok(db)
}
