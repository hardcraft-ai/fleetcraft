// SPDX-License-Identifier: Apache-2.0
use fleetcraft_server::{app::App, auth::*, battery, change, connect, ingest, rest};
use std::{sync::Arc, time::Duration};

const HELP: &str = "fleetcraft-server: the FleetCraft core

  fleetcraft-server serve                       answer on FLEETCRAFT_LISTEN
  fleetcraft-server token NAME ROLE [DAYS]      make a token for the whole organisation and print it
                                                ROLE: adapter viewer operator installer maintainer administrator

  DATABASE_URL          postgresql://user@host/database?sslmode=verify-full; the password may be in PGPASSWORD
  FLEETCRAFT_SCHEMA     schema in the database (fleetcraft)
  FLEETCRAFT_LISTEN     address and port (127.0.0.1:8090). There is no TLS here: put a proxy in front of it
";

#[tokio::main]
async fn main() {
    if let Err(e) = run().await {
        eprintln!("fleetcraft-server: {e}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    if !matches!(args[..], ["serve"] | ["token", _, _] | ["token", _, _, _]) {
        print!("{HELP}");
        return Ok(());
    }
    let env = |name: &str, default: &str| std::env::var(name).unwrap_or_else(|_| default.into());
    let url = std::env::var("DATABASE_URL").map_err(|_| "DATABASE_URL is not set, see --help")?;
    let db = connect(&url, &env("FLEETCRAFT_SCHEMA", "fleetcraft")).await?;
    let app = App::open(db, Arc::new(chrono::Utc::now)).await?;

    if let ["token", name, role, days @ ..] = args.as_slice() {
        let role = Role::parse(role).ok_or("no such role, see --help")?;
        let days = days.first().map(|d| d.parse()).transpose()?;
        let area = sqlx::query_scalar("select id from area where parent_id is null").fetch_one(&app.db).await?;
        let me = Caller { name: "command line".into(), role: Role::Administrator, area };
        let made = change::token(&app, &me, change::NewToken { name: (*name).into(), role, area: None, days }).await?;
        println!("{}", made["token"].as_str().unwrap_or_default());
        return Ok(());
    }

    let listen = env("FLEETCRAFT_LISTEN", "127.0.0.1:8090");
    let listener = tokio::net::TcpListener::bind(&listen).await?;
    println!("fleetcraft-server listens on {}", listener.local_addr()?);
    let watch = app.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(10));
        let mut round = 0u64;
        loop {
            round = round.wrapping_add(1);
            tick.tick().await;
            if let Err(e) = ingest::check(&watch).await {
                eprintln!("alarms were not checked: {e}");
            }
            if round.is_multiple_of(30) {
                if let Err(e) = watch.snapshot().await {
                    eprintln!("the model's memory was not stored: {e}");
                }
            }
            if round % 360 == 1 {
                if let Err(e) = battery::refresh(&watch).await {
                    eprintln!("the batteries were not computed: {e}");
                }
            }
        }
    });
    axum::serve(listener, rest::router(app.clone())).with_graceful_shutdown(stop()).await?;
    app.snapshot().await?;
    Ok(())
}

async fn stop() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! { _ = term.recv() => {}, _ = tokio::signal::ctrl_c() => {} }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
