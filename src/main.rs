mod access;
mod cache;
mod chart;
mod config;
mod ogc;
mod protected;
mod render;
mod server;
mod tiles;

#[tokio::main]
async fn main() {
    // A kernel core-pipe handler may run even when RLIMIT_CORE is zero.
    #[cfg(target_os = "linux")]
    if unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } != 0 {
        eprintln!("enc-server: could not disable process dumps");
        std::process::exit(1);
    }
    if let Err(error) = server::run().await {
        eprintln!("enc-server: {error}");
        std::process::exit(1);
    }
}
