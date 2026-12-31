//! fitness-server binary (FND-07): thin entry point. All behaviour
//! lives in the `fitness_server` library; this file only loads the
//! configuration (FND-06), opens the database (migrations included),
//! starts the periodic rate-limiter pruning task (SEC-02), and serves
//! `build_app` with peer addresses available to handlers (SEC-02).

#![forbid(unsafe_code)]

use fitness_server::{build_app, Config};
use std::net::SocketAddr;

#[tokio::main]
async fn main() {
    let config = Config::from_env_result().expect("load fitness configuration");
    let state = fitness_server::db::Db::open(&config).expect("open fitness database");

    // Periodic pruning (SEC-02): expired rate-limit buckets plus
    // auth_lockouts rows older than the 1-hour window (item 15).
    let rate = state.rate.clone();
    let prune_state = state.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            let now = fitness_server::common::now_unix();
            rate.prune_expired(now);
            fitness_server::middleware::rate_limit::prune_auth_lockouts(&prune_state, now);
        }
    });

    let app = build_app(state);
    let addr = config.listen_addr();
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .expect("bind fitness server");
    let local = listener.local_addr().expect("bound address");
    println!(
        "fitness server listening on http://{} (config: {})",
        local, config.config_source
    );
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
    .expect("serve fitness");
}
