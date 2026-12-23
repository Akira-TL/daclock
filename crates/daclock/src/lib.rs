pub mod backend;
pub mod dsp;
pub mod engine;
pub mod host_config;
pub mod host_service;
pub mod i18n;
#[cfg(windows)]
pub mod platform_win;

pub use backend::{AudioBackend, BackendError, MemoryAudioBackend};
pub use dsp::{LoopbackResampler, ResamplerError, SoftLimiterMixer, db_to_linear, soft_limit};
pub use engine::{DacLockEngine, EngineConfig, EngineError, NegotiatedRate};
pub use host_config::HostConfig;
pub use host_service::handle_control_request;
pub use i18n::{ResolvedLang, UiLanguage};
