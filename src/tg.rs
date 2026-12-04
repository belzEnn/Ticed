// Telegram backend adapter and backend-specific implementation.

mod adapter;
mod mapping;
mod player;
mod recorder;

pub(crate) use adapter::{Adapter, AdapterCommandError};
