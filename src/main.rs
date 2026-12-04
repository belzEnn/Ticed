// Application entry point and startup wiring.

mod app;
mod config;
mod domain;
mod perf_log;
mod tg;
mod ui;

use anyhow::Context;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _ = dotenvy::dotenv();
    let fixture = cfg!(feature = "native-perf") && std::env::var_os("TG_PERF_FIXTURE").is_some();
    let test_dc_required = std::env::var_os("TG_PERF_TEST_DC").is_some();
    let subscriber = tracing_subscriber::fmt().with_env_filter(
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
    );
    let _log_drain = if fixture || test_dc_required {
        let (sink, drain) =
            perf_log::Sink::start().context("failed to start performance logging")?;
        subscriber.with_writer(sink).with_ansi(false).init();
        tracing::debug!(target: "tg_desktop_rs::perf", event = "start");
        Some(drain)
    } else {
        subscriber.init();
        None
    };

    #[cfg(feature = "native-perf")]
    if fixture {
        return ui::run_perf_fixture().map_err(Into::into);
    }

    let config =
        config::Config::load("config.toml").context("failed to load application config")?;
    anyhow::ensure!(
        !test_dc_required || config.use_test_dc(),
        "the performance run requires test_dc = true"
    );
    let data_dir = config
        .data_dir()
        .context("failed to resolve application data directory")?;
    tracing::info!(data_dir = %data_dir.display(), "configuration loaded");

    let credentials = config
        .api_credentials()
        .context("invalid Telegram API credentials")?;
    let draft_store = app::DraftStore::start(data_dir.join(if config.use_test_dc() {
        "drafts-test"
    } else {
        "drafts"
    }))
    .context("failed to start the draft journal")?;
    let backend = tg::Adapter::new(config.use_test_dc(), credentials, data_dir)
        .context("failed to start Telegram backend")?;

    let (voice_shutdown, mut voice_worker) = tokio::sync::mpsc::unbounded_channel();
    let result = ui::run(
        backend.clone(),
        config.color_scheme(),
        draft_store.clone(),
        voice_shutdown,
    );
    if let Err(error) =
        app::finish_shutdown(&backend, &draft_store, voice_worker.try_recv().ok()).await
    {
        tracing::warn!(%error, "Telegram shutdown did not complete cleanly");
    }
    domain::flush_clipboard_cleanup();
    result?;
    Ok(())
}
