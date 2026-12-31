// SPDX-License-Identifier: Apache-2.0
use crate::{app::App, error::*};
use axum::{extract::FromRequestParts, http::request::Parts};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// From the least to the most. An adapter stands apart: it brings events in and sees nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Adapter,
    Viewer,
    Operator,
    Installer,
    Maintainer,
    Administrator,
}

impl Role {
    const ALL: [(Role, &'static str); 6] = [
        (Role::Adapter, "adapter"),
        (Role::Viewer, "viewer"),
        (Role::Operator, "operator"),
        (Role::Installer, "installer"),
        (Role::Maintainer, "maintainer"),
        (Role::Administrator, "administrator"),
    ];

    pub fn name(self) -> &'static str {
        Self::ALL[self as usize].1
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.iter().find(|(_, n)| *n == name).map(|(r, _)| *r)
    }
}

/// Who asks, with what role, and for which area and everything below it.
#[derive(Clone, Debug)]
pub struct Caller {
    pub name: String,
    pub role: Role,
    pub area: i64,
}

impl Caller {
    pub fn need(&self, role: Role) -> Result<()> {
        if self.role >= role {
            Ok(())
        } else {
            Err(Error::forbidden(format!("this needs the role {}, the token has {}", role.name(), self.role.name())))
        }
    }

    /// The area must be the caller's own or below it.
    pub async fn reach(&self, db: impl sqlx::PgExecutor<'_>, area: i64, what: &str) -> Result<()> {
        let ok: bool = sqlx::query_scalar("select $2 in (select below($1))").bind(self.area).bind(area).fetch_one(db).await?;
        if ok {
            Ok(())
        } else {
            Err(Error::not_found(what))
        }
    }
}

/// A new secret and what is stored of it.
pub fn new_token() -> (String, Vec<u8>) {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("the system gives random numbers");
    let token = bytes.iter().fold(String::from("fct_"), |s, b| s + &format!("{b:02x}"));
    let hash = hash(&token);
    (token, hash)
}

fn hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

impl FromRequestParts<App> for Caller {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self> {
        let header = parts.headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("");
        let token = header.strip_prefix("Bearer ").ok_or_else(Error::unauthorized)?;
        let row: Option<(i64, String, String, i64, Option<DateTime<Utc>>)> =
            sqlx::query_as("select id, name, role, area_id, expires from token where hash = $1 and revoked is null")
                .bind(hash(token))
                .fetch_optional(&app.db)
                .await?;
        let (id, name, role, area, expires) = row.ok_or_else(Error::unauthorized)?;
        if expires.is_some_and(|e| e <= app.now()) {
            return Err(Error::unauthorized());
        }
        let role = Role::parse(&role).ok_or_else(Error::unauthorized)?;
        Ok(Self { name: format!("{name} (token {id})"), role, area })
    }
}
