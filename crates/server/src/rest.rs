// SPDX-License-Identifier: Apache-2.0
use crate::{app::App, ask, auth::Caller, change, error::*, ingest, mcp, metrics, next, page};
use axum::{
    extract::{DefaultBodyLimit, FromRequest, FromRequestParts, Path, Request},
    routing::{get, post},
    Json, Router,
};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};

type State = axum::extract::State<App>;
type Answer = Result<Json<Value>>;

/// A JSON body. What is wrong with it is told in the same form as other errors.
struct Body<T>(T);

impl<T: DeserializeOwned> FromRequest<App> for Body<T> {
    type Rejection = Error;
    async fn from_request(r: Request, app: &App) -> Result<Self> {
        let Json(v) = Json::<T>::from_request(r, app).await.map_err(|e| Error { status: e.status(), message: e.body_text() })?;
        Ok(Self(v))
    }
}

struct Query<T>(T);

impl<T: DeserializeOwned> FromRequestParts<App> for Query<T> {
    type Rejection = Error;
    async fn from_request_parts(p: &mut axum::http::request::Parts, app: &App) -> Result<Self> {
        let q = axum::extract::Query::<T>::from_request_parts(p, app).await.map_err(|e| Error::bad(e.body_text()))?;
        Ok(Self(q.0))
    }
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct InArea {
    area: Option<i64>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct AlarmSearch {
    #[serde(default)]
    ended: bool,
    limit: Option<i64>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Days {
    days: Option<i64>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct AuditPage {
    before: Option<i64>,
    limit: Option<i64>,
}

pub fn router(app: App) -> Router {
    let v1 = Router::new()
        .route("/me", get(|c: Caller| async move { Json(json!({ "name": c.name, "role": c.role, "area": c.area })) }))
        .route("/overview", get(|a: State, c: Caller| async move { answer(ask::overview(&a, &c).await) }))
        .route(
            "/areas",
            get(|a: State, c: Caller| async move { answer(ask::areas(&a, &c).await) })
                .post(|a: State, c: Caller, b: Body<_>| async move { answer(change::area(&a, &c, b.0).await) }),
        )
        .route(
            "/places",
            get(|a: State, c: Caller, q: Query<InArea>| async move { answer(ask::places(&a, &c, q.0.area).await) })
                .post(|a: State, c: Caller, b: Body<_>| async move { answer(change::place(&a, &c, b.0).await) }),
        )
        .route(
            "/places/{id}/measurements",
            get(|a: State, c: Caller, Path(id): Path<i64>, q: Query<_>| async move { answer(ask::measurements(&a, &c, id, q.0).await) }),
        )
        .route(
            "/places/{id}/install",
            post(|a: State, c: Caller, Path(id): Path<i64>, b: Body<_>| async move { answer(change::install(&a, &c, id, b.0).await) }),
        )
        .route(
            "/device-types",
            get(|a: State, c: Caller| async move { answer(ask::types(&a, &c).await) })
                .post(|a: State, c: Caller, b: Body<_>| async move { answer(change::device_type(&a, &c, b.0).await) }),
        )
        .route(
            "/device-types/{id}/battery",
            post(|a: State, c: Caller, Path(id): Path<String>, b: Body<_>| async move { answer(change::battery(&a, &c, &id, b.0).await) }),
        )
        .route(
            "/devices",
            get(|a: State, c: Caller, q: Query<_>| async move { answer(ask::devices(&a, &c, q.0).await) })
                .post(|a: State, c: Caller, b: Body<_>| async move { answer(change::device(&a, &c, b.0).await) }),
        )
        .route(
            "/devices/{id}",
            get(|a: State, c: Caller, Path(id): Path<String>| async move { answer(ask::device(&a, &c, &id).await) }),
        )
        .route(
            "/devices/{id}/life",
            post(|a: State, c: Caller, Path(id): Path<String>, b: Body<_>| async move { answer(change::life(&a, &c, &id, b.0).await) }),
        )
        .route(
            "/devices/{id}/metrics",
            get(|a: State, c: Caller, Path(id): Path<String>, q: Query<Days>| async move {
                answer(metrics::device(&a, &c, &id, q.0.days).await)
            }),
        )
        .route("/next", get(|a: State, c: Caller, q: Query<_>| async move { answer(next::next(&a, &c, q.0).await) }))
        .route("/metrics", get(|a: State, c: Caller, q: Query<_>| async move { answer(metrics::fleet(&a, &c, q.0).await) }))
        .route("/findings", get(|a: State, c: Caller, q: Query<_>| async move { answer(metrics::findings(&a, &c, q.0).await) }))
        .route("/events", post(|a: State, c: Caller, b: Body<_>| async move { answer(ingest::events(&a, &c, b.0).await) }))
        .route(
            "/alarms",
            get(|a: State, c: Caller, q: Query<AlarmSearch>| async move { answer(ask::alarms(&a, &c, q.0.ended, q.0.limit).await) }),
        )
        .route(
            "/alarms/{id}/acknowledge",
            post(|a: State, c: Caller, Path(id): Path<i64>| async move { answer(change::acknowledge(&a, &c, id).await) }),
        )
        .route(
            "/audit",
            get(|a: State, c: Caller, q: Query<AuditPage>| async move { answer(ask::audit(&a, &c, q.0.before, q.0.limit).await) }),
        )
        .route(
            "/tokens",
            get(|a: State, c: Caller| async move { answer(ask::tokens(&a, &c).await) })
                .post(|a: State, c: Caller, b: Body<_>| async move { answer(change::token(&a, &c, b.0).await) }),
        )
        .route(
            "/tokens/{id}/revoke",
            post(|a: State, c: Caller, Path(id): Path<i64>| async move { answer(change::revoke(&a, &c, id).await) }),
        );
    Router::new()
        .merge(page::routes())
        .nest("/api/v1", v1)
        .route("/mcp", post(mcp::post))
        .route("/metrics", get(|a: State, c: Caller| async move { metrics::prometheus(&a, &c).await }))
        .route("/health", get(|| async { "ok" }))
        .fallback(|| async { Error::not_found("page") })
        .layer(DefaultBodyLimit::max(8 * 1024 * 1024))
        .with_state(app)
}

fn answer(r: Result<Value>) -> Answer {
    r.map(Json)
}
