use messaging_server::config::ServerSettings;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("messaging_server=info,tower_http=info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let settings = ServerSettings::from_env();
    if let Err(err) = messaging_server::serve(settings).await {
        tracing::error!("Relay server exited with error: {err}");
        std::process::exit(1);
    }
}
