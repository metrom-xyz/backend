use thiserror::Error;
use tracing::subscriber::SetGlobalDefaultError;
use tracing_log::log_tracer::SetLoggerError;
use tracing_subscriber::{
    EnvFilter, FmtSubscriber,
    filter::{FromEnvError, LevelFilter},
};

#[derive(Error, Debug)]
pub enum SetupTracingError {
    #[error("Could not setup env filter")]
    EnvFilter(#[source] FromEnvError),
    #[error("Could not setup log to tracing bridge")]
    LogTracer(#[source] SetLoggerError),
    #[error("Could not setup global subscriber")]
    GlobalSubscriber(#[source] SetGlobalDefaultError),
}

pub fn setup() -> Result<(), SetupTracingError> {
    tracing_log::LogTracer::init().map_err(SetupTracingError::LogTracer)?;

    let tracing_env_filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .from_env()
        .map_err(SetupTracingError::EnvFilter)?;

    let subscriber = FmtSubscriber::builder()
        .json()
        .with_target(true)
        .with_span_list(true)
        .with_current_span(false)
        .with_env_filter(tracing_env_filter)
        .with_ansi(false)
        .finish();

    tracing::subscriber::set_global_default(subscriber).map_err(SetupTracingError::GlobalSubscriber)
}
