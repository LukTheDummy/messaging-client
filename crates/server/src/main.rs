use messaging_server::config::ServerSettings;
use tracing_subscriber::EnvFilter;
use uuid::Uuid;

#[tokio::main]
async fn main() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("messaging_server=info,tower_http=info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let mut settings = ServerSettings::from_env();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match settings.apply_cli_args(&args) {
        Ok(true) => {
            print!("{}", ServerSettings::cli_help_text());
            return;
        }
        Ok(false) => {}
        Err(err) => {
            eprintln!("Error: {err}\n\n{}", ServerSettings::cli_help_text());
            std::process::exit(2);
        }
    }

    if settings.admin_token.is_none() {
        let generated = format!("relay_admin_{}", Uuid::new_v4().simple());
        tracing::info!(
            "No RELAY_ADMIN_TOKEN set; generated ephemeral admin token for this session: {}",
            generated
        );
        settings.admin_token = Some(generated);
    }

    if let Err(err) = messaging_server::serve(settings).await {
        tracing::error!("Relay server exited with error: {err}");
        std::process::exit(1);
    }
}
