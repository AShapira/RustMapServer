mod access;
mod cache;
mod chart;
mod config;
mod ogc;
mod presentation;
mod protected;
mod render;
mod server;
mod tiles;
fn configure_logging() -> Result<(), String> {
    use tracing_subscriber::{filter::Targets, prelude::*};
    let level = std::env::var("RUSTMAP_LOG_LEVEL")
        .unwrap_or_else(|_| "info".into())
        .parse::<tracing::Level>()
        .map_err(|_| "RUSTMAP_LOG_LEVEL must be error, warn, info, debug or trace")?;
    let filter = Targets::new().with_target("enc_server", level);
    let fmt = tracing_subscriber::fmt::layer()
        .with_writer(std::io::stderr)
        .with_target(false);
    match std::env::var("RUSTMAP_LOG_FORMAT")
        .as_deref()
        .unwrap_or("text")
    {
        "json" => tracing_subscriber::registry()
            .with(fmt.json().flatten_event(true).with_filter(filter))
            .init(),
        "text" => tracing_subscriber::registry()
            .with(fmt.without_time().with_level(false).with_filter(filter))
            .init(),
        _ => return Err("RUSTMAP_LOG_FORMAT must be text or json".into()),
    }
    Ok(())
}

#[tokio::main]
async fn main() {
    if let Err(error) = configure_logging() {
        eprintln!("enc-server: {error}");
        std::process::exit(1);
    }
    // A kernel core-pipe handler may run even when RLIMIT_CORE is zero.
    #[cfg(target_os = "linux")]
    if unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } != 0 {
        tracing::error!("enc-server: could not disable process dumps");
        std::process::exit(1);
    }
    if let Err(error) = server::run().await {
        tracing::error!("enc-server: {error}");
        std::process::exit(1);
    }
}
