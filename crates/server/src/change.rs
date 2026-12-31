// SPDX-License-Identifier: Apache-2.0
//! Everything that changes something. Each change checks the role and the area, and leaves a line in the audit log.
use crate::{app::*, auth::*, error::*};
use chrono::{DateTime, Utc};
use fleetcraft_model::battery::Battery;
use serde::Deserialize;
use serde_json::{json, Value};

fn added<'a>(who: &'a Caller, action: &'a str, object: String, area: i64, after: Value) -> Change<'a> {
    Change { who: &who.name, action, object, area, before: None, after: Some(after) }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewArea {
    pub parent: i64,
    pub name: String,
    #[serde(default)]
    pub site: bool,
}

pub async fn area(app: &App, c: &Caller, a: NewArea) -> Result<Value> {
    c.need(Role::Maintainer)?;
    let mut tx = app.db.begin().await?;
    c.reach(&mut *tx, a.parent, "area").await?;
    let id: i64 = sqlx::query_scalar("insert into area (parent_id, name, site) values ($1, $2, $3) returning id")
        .bind(a.parent)
        .bind(a.name.trim())
        .bind(a.site)
        .fetch_one(&mut *tx)
        .await?;
    let made = json!({ "id": id, "parent": a.parent, "name": a.name.trim(), "site": a.site });
    app.audit(&mut tx, added(c, "added", format!("area {id}"), id, made.clone())).await?;
    tx.commit().await?;
    Ok(made)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewPlace {
    pub area: i64,
    pub name: String,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub accuracy_m: Option<f32>,
    pub directions: Option<String>,
}

pub async fn place(app: &App, c: &Caller, p: NewPlace) -> Result<Value> {
    c.need(Role::Installer)?;
    let mut tx = app.db.begin().await?;
    c.reach(&mut *tx, p.area, "area").await?;
    let id: i64 = sqlx::query_scalar(
        "insert into place (area_id, name, lat, lon, accuracy_m, directions) values ($1, $2, $3, $4, $5, $6) returning id",
    )
    .bind(p.area)
    .bind(p.name.trim())
    .bind(p.lat)
    .bind(p.lon)
    .bind(p.accuracy_m)
    .bind(&p.directions)
    .fetch_one(&mut *tx)
    .await?;
    let made = json!({ "id": id, "area": p.area, "name": p.name.trim(), "lat": p.lat, "lon": p.lon, "accuracy_m": p.accuracy_m, "directions": p.directions });
    app.audit(&mut tx, added(c, "added", format!("place {id}"), p.area, made.clone())).await?;
    tx.commit().await?;
    Ok(made)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewType {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub hub: bool,
    #[serde(default)]
    pub sensor: bool,
    pub interval_s: i32,
    pub battery: Option<Battery>,
}

fn checked(b: &Option<Battery>) -> Result<Option<Value>> {
    match b.as_ref().and_then(Battery::fault) {
        Some(fault) => Err(Error::bad(fault)),
        None => Ok(b.as_ref().map(|b| json!(b))),
    }
}

async fn whole(tx: &mut sqlx::PgConnection, c: &Caller) -> Result<()> {
    let whole: bool = sqlx::query_scalar("select parent_id is null from area where id = $1").bind(c.area).fetch_one(tx).await?;
    whole.then_some(()).ok_or_else(|| Error::forbidden("device types are common to all: this needs a token for the whole organisation"))
}

/// Tells what battery the devices of a type have, or with null that they have none. What was learned of the old one is forgotten.
pub async fn battery(app: &App, c: &Caller, id: &str, b: Option<Battery>) -> Result<Value> {
    c.need(Role::Maintainer)?;
    let new = checked(&b)?;
    let mut tx = app.db.begin().await?;
    whole(&mut tx, c).await?;
    let was: Option<Option<Value>> =
        sqlx::query_scalar("select battery from device_type where id = $1 for update").bind(id).fetch_optional(&mut *tx).await?;
    let was = was.ok_or_else(|| Error::not_found("device type"))?;
    if was != new {
        sqlx::query("update device_type set battery = $2, learned = null where id = $1").bind(id).bind(&new).execute(&mut *tx).await?;
        sqlx::query("delete from battery_run where type_id = $1").bind(id).execute(&mut *tx).await?;
        sqlx::query("delete from battery where device_id in (select id from device where type_id = $1)").bind(id).execute(&mut *tx).await?;
        let object = format!("device type {id}");
        app.audit(&mut tx, Change { who: &c.name, action: "changed", object, area: c.area, before: was, after: new.clone() }).await?;
    }
    tx.commit().await?;
    Ok(json!({ "id": id, "battery": new }))
}

/// Types are common to all areas, so adding one needs the whole organisation.
pub async fn device_type(app: &App, c: &Caller, t: NewType) -> Result<Value> {
    c.need(Role::Maintainer)?;
    let mut tx = app.db.begin().await?;
    whole(&mut tx, c).await?;
    let battery = checked(&t.battery)?;
    sqlx::query("insert into device_type (id, name, hub, sensor, interval_s, battery) values ($1, $2, $3, $4, $5, $6)")
        .bind(&t.id)
        .bind(&t.name)
        .bind(t.hub)
        .bind(t.sensor)
        .bind(t.interval_s)
        .bind(&battery)
        .execute(&mut *tx)
        .await?;
    let made = json!({ "id": t.id, "name": t.name, "hub": t.hub, "sensor": t.sensor, "interval_s": t.interval_s, "battery": battery });
    app.audit(&mut tx, added(c, "added", format!("device type {}", t.id), c.area, made.clone())).await?;
    tx.commit().await?;
    Ok(made)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewDevice {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    /// Where it is in stock. The caller's own area if not given.
    pub area: Option<i64>,
    pub interval_s: Option<i32>,
}

pub async fn device(app: &App, c: &Caller, d: NewDevice) -> Result<Value> {
    c.need(Role::Maintainer)?;
    let area = d.area.unwrap_or(c.area);
    let mut tx = app.db.begin().await?;
    c.reach(&mut *tx, area, "area").await?;
    sqlx::query("insert into device (id, type_id, area_id, interval_s) values ($1, $2, $3, $4)")
        .bind(&d.id)
        .bind(&d.kind)
        .bind(area)
        .bind(d.interval_s)
        .execute(&mut *tx)
        .await?;
    let made = json!({ "id": d.id, "type": d.kind, "area": area, "interval_s": d.interval_s, "life": "in_stock" });
    app.audit(&mut tx, added(c, "added", format!("device {}", d.id), area, made.clone())).await?;
    tx.commit().await?;
    Ok(made)
}

/// The device, locked for the change: its life and area.
async fn locked(tx: &mut sqlx::PgConnection, id: &str) -> Result<(String, i64)> {
    let d: Option<(String, i64)> =
        sqlx::query_as("select life, area_id from device where id = $1 for update").bind(id).fetch_optional(tx).await?;
    d.ok_or_else(|| Error::not_found("device"))
}

/// What the model must know at once. The memory is stored too, so that a restart does not mix the old place with the new.
async fn moved(app: &App) -> Result<()> {
    app.sync().await?;
    app.snapshot().await
}

async fn put(app: &App, tx: &mut sqlx::PgConnection, c: &Caller, id: &str, place: i64, area: i64, now: DateTime<Utc>) -> Result<()> {
    // Scanning the label is enough to take a device from stock, wherever the stock is.
    let (life, _) = locked(&mut *tx, id).await?;
    if life != "in_stock" {
        return Err(Error::conflict(format!("the device is {life}, only one in stock can be installed")));
    }
    sqlx::query("insert into placement (device_id, place_id, since) values ($1, $2, $3)")
        .bind(id)
        .bind(place)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    sqlx::query("update device set life = 'installed', area_id = $2 where id = $1").bind(id).bind(area).execute(&mut *tx).await?;
    let change = Change {
        who: &c.name,
        action: "installed",
        object: format!("device {id}"),
        area,
        before: Some(json!({ "life": life })),
        after: Some(json!({ "life": "installed", "place": place })),
    };
    app.audit(tx, change).await
}

async fn take(app: &App, tx: &mut sqlx::PgConnection, c: &Caller, id: &str, life: &str, now: DateTime<Utc>) -> Result<()> {
    if !["in_stock", "in_repair", "retired"].contains(&life) {
        return Err(Error::bad("a removed device goes to in_stock, in_repair or retired"));
    }
    let (was, area) = locked(&mut *tx, id).await?;
    c.reach(&mut *tx, area, "device").await?;
    let place: Option<i64> =
        sqlx::query_scalar("update placement set until = $2 where device_id = $1 and until is null returning place_id")
            .bind(id)
            .bind(now)
            .fetch_optional(&mut *tx)
            .await?;
    let place = place.ok_or_else(|| Error::conflict(format!("the device is {was}, it is not in any place")))?;
    sqlx::query("update device set life = $2 where id = $1").bind(id).bind(life).execute(&mut *tx).await?;
    let change = Change {
        who: &c.name,
        action: "removed",
        object: format!("device {id}"),
        area,
        before: Some(json!({ "life": was, "place": place })),
        after: Some(json!({ "life": life })),
    };
    app.audit(tx, change).await
}

async fn area_of_place(tx: &mut sqlx::PgConnection, c: &Caller, place: i64) -> Result<i64> {
    let area: Option<i64> =
        sqlx::query_scalar("select area_id from place where id = $1").bind(place).fetch_optional(&mut *tx).await?;
    let area = area.ok_or_else(|| Error::not_found("place"))?;
    c.reach(&mut *tx, area, "place").await?;
    Ok(area)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Install {
    pub device: String,
    /// Where the device that is there now goes: in_stock, in_repair or retired. Needed only in a swap.
    pub old_goes_to: Option<String>,
}

/// Puts a device from stock into a place. If the place has one already, it is a swap: the curve of the place goes on.
pub async fn install(app: &App, c: &Caller, place: i64, i: Install) -> Result<Value> {
    c.need(Role::Installer)?;
    let now = app.now();
    let mut tx = app.db.begin().await?;
    let area = area_of_place(&mut tx, c, place).await?;
    let old: Option<String> = sqlx::query_scalar("select device_id from placement where place_id = $1 and until is null")
        .bind(place)
        .fetch_optional(&mut *tx)
        .await?;
    match (&old, &i.old_goes_to) {
        (Some(old), Some(life)) => take(app, &mut tx, c, old, life, now).await?,
        (Some(old), None) => {
            return Err(Error::conflict(format!("the place has the device {old}: tell with old_goes_to where it goes")))
        }
        _ => {}
    }
    put(app, &mut tx, c, &i.device, place, area, now).await?;
    tx.commit().await?;
    moved(app).await?;
    Ok(json!({ "place": place, "device": i.device, "removed": old, "since": now }))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Life {
    pub life: String,
}

/// Takes a device from its place, or changes the life of one that is not in the field.
pub async fn life(app: &App, c: &Caller, id: &str, to: Life) -> Result<Value> {
    c.need(Role::Installer)?;
    let mut tx = app.db.begin().await?;
    let (was, area) = locked(&mut tx, id).await?;
    c.reach(&mut *tx, area, "device").await?;
    match (was.as_str(), to.life.as_str()) {
        ("installed" | "in_use", new) => take(app, &mut tx, c, id, new, app.now()).await?,
        ("made" | "in_repair", "in_stock") | ("made" | "in_stock", "in_repair") | ("made" | "in_stock" | "in_repair", "retired") => {
            sqlx::query("update device set life = $2 where id = $1").bind(id).bind(&to.life).execute(&mut *tx).await?;
            let change = Change {
                who: &c.name,
                action: "changed",
                object: format!("device {id}"),
                area,
                before: Some(json!({ "life": was })),
                after: Some(json!({ "life": to.life })),
            };
            app.audit(&mut tx, change).await?;
        }
        (was, new) => return Err(Error::conflict(format!("a device that is {was} cannot become {new} this way"))),
    }
    tx.commit().await?;
    moved(app).await?;
    Ok(json!({ "id": id, "life": to.life }))
}

pub async fn acknowledge(app: &App, c: &Caller, id: i64) -> Result<Value> {
    c.need(Role::Operator)?;
    let now = app.now();
    let mut tx = app.db.begin().await?;
    let a: Option<(i64, Option<DateTime<Utc>>, Option<DateTime<Utc>>)> =
        sqlx::query_as("select area_id, acknowledged, ended from alarm where id = $1 for update").bind(id).fetch_optional(&mut *tx).await?;
    let (area, acknowledged, ended) = a.ok_or_else(|| Error::not_found("alarm"))?;
    c.reach(&mut *tx, area, "alarm").await?;
    if acknowledged.is_some() || ended.is_some() {
        return Err(Error::conflict("the alarm has been acknowledged or has ended already"));
    }
    sqlx::query("update alarm set acknowledged = $2, acknowledged_by = $3 where id = $1")
        .bind(id)
        .bind(now)
        .bind(&c.name)
        .execute(&mut *tx)
        .await?;
    app.audit(&mut tx, added(c, "acknowledged", format!("alarm {id}"), area, json!({ "acknowledged": now }))).await?;
    tx.commit().await?;
    Ok(json!({ "id": id, "acknowledged": now, "acknowledged_by": c.name }))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewToken {
    pub name: String,
    pub role: Role,
    pub area: Option<i64>,
    /// Days until it ends. Without it the token is valid until revoked.
    pub days: Option<u32>,
}

/// The secret is in the answer and nowhere else.
pub async fn token(app: &App, c: &Caller, t: NewToken) -> Result<Value> {
    c.need(Role::Administrator)?;
    let area = t.area.unwrap_or(c.area);
    let now = app.now();
    let expires = t.days.map(|d| now + chrono::Duration::days(d.into()));
    let (secret, hash) = new_token();
    let mut tx = app.db.begin().await?;
    c.reach(&mut *tx, area, "area").await?;
    let id: i64 = sqlx::query_scalar(
        "insert into token (name, hash, role, area_id, created, expires) values ($1, $2, $3, $4, $5, $6) returning id",
    )
    .bind(t.name.trim())
    .bind(hash)
    .bind(t.role.name())
    .bind(area)
    .bind(now)
    .bind(expires)
    .fetch_one(&mut *tx)
    .await?;
    let mut made = json!({ "id": id, "name": t.name.trim(), "role": t.role, "area": area, "expires": expires });
    app.audit(&mut tx, added(c, "added", format!("token {id}"), area, made.clone())).await?;
    tx.commit().await?;
    made["token"] = json!(secret);
    Ok(made)
}

pub async fn revoke(app: &App, c: &Caller, id: i64) -> Result<Value> {
    c.need(Role::Administrator)?;
    let now = app.now();
    let mut tx = app.db.begin().await?;
    let area: Option<i64> = sqlx::query_scalar("update token set revoked = $2 where id = $1 and revoked is null returning area_id")
        .bind(id)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await?;
    let area = area.ok_or_else(|| Error::not_found("token"))?;
    c.reach(&mut *tx, area, "token").await?;
    app.audit(&mut tx, added(c, "revoked", format!("token {id}"), area, json!({ "revoked": now }))).await?;
    tx.commit().await?;
    Ok(json!({ "id": id, "revoked": now }))
}
