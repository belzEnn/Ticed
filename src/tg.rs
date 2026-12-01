// Telegram backend adapter and backend-specific implementation.

mod adapter;
mod mapping;
mod player;

pub(crate) use adapter::{Adapter, AdapterCommandError};
