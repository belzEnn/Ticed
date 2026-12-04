//! Serializes durable composer edits independently of the UI and network.

use std::{
    fs::{File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
};

use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;

type DraftKey = (i64, i64);

/// Local draft and its synchronization state.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(crate) struct Record {
    pub revision: u64,
    pub text: String,
    pub dirty: bool,
}

#[derive(Clone)]
pub(crate) struct Store(mpsc::Sender<Operation>);

enum Operation {
    Read(DraftKey, oneshot::Sender<io::Result<Option<Record>>>),
    Write(DraftKey, Record, oneshot::Sender<io::Result<()>>),
    Replace(DraftKey, u64, Record, oneshot::Sender<io::Result<bool>>),
    Flush(oneshot::Sender<()>),
}

impl Store {
    pub(crate) fn start(root: PathBuf) -> io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("draft-journal".into())
            .spawn(move || {
                for operation in rx {
                    match operation {
                        Operation::Read(key, reply) => {
                            let _ = reply.send(read(&path(&root, key)));
                        }
                        Operation::Write(key, record, reply) => {
                            let _ = reply.send(write(&path(&root, key), &record));
                        }
                        Operation::Replace(key, revision, record, reply) => {
                            let path = path(&root, key);
                            let result = read(&path).and_then(|current| {
                                let matches =
                                    current.is_some_and(|current| current.revision == revision);
                                if matches {
                                    write(&path, &record)?;
                                }
                                Ok(matches)
                            });
                            let _ = reply.send(result);
                        }
                        Operation::Flush(reply) => {
                            let _ = reply.send(());
                        }
                    }
                }
            })?;
        Ok(Self(tx))
    }

    pub(super) fn read(&self, key: DraftKey) -> oneshot::Receiver<io::Result<Option<Record>>> {
        let (reply, result) = oneshot::channel();
        let _ = self.0.send(Operation::Read(key, reply));
        result
    }

    pub(super) fn write(&self, key: DraftKey, record: Record) -> oneshot::Receiver<io::Result<()>> {
        let (reply, result) = oneshot::channel();
        let _ = self.0.send(Operation::Write(key, record, reply));
        result
    }

    pub(super) fn replace(
        &self,
        key: DraftKey,
        revision: u64,
        record: Record,
    ) -> oneshot::Receiver<io::Result<bool>> {
        let (reply, result) = oneshot::channel();
        let _ = self
            .0
            .send(Operation::Replace(key, revision, record, reply));
        result
    }

    pub(super) fn flush(&self) -> oneshot::Receiver<()> {
        let (reply, result) = oneshot::channel();
        let _ = self.0.send(Operation::Flush(reply));
        result
    }
}

fn path(root: &Path, (account, chat): DraftKey) -> PathBuf {
    root.join(format!("{account}_{chat}.toml"))
}

fn read(path: &Path) -> io::Result<Option<Record>> {
    match std::fs::read_to_string(path) {
        Ok(text) => toml::from_str(&text).map(Some).map_err(io::Error::other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn write(path: &Path, record: &Record) -> io::Result<()> {
    let root = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing draft directory"))?;
    let mut directories = std::fs::DirBuilder::new();
    directories.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        directories.mode(0o700);
    }
    directories.create(root)?;
    let staging = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut options = OpenOptions::new();
    options.create(true).truncate(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(&staging)?;
    file.write_all(
        toml::to_string(record)
            .map_err(io::Error::other)?
            .as_bytes(),
    )?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(staging, path)?;
    #[cfg(unix)]
    File::open(root)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_send_confirmation_cannot_clear_a_newer_persisted_draft() {
        let root = std::env::temp_dir().join(format!(
            "ticed-draft-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        let account_chat = (123, 456);
        let store = Store::start(root.clone()).unwrap();
        let first = Record {
            revision: 1,
            text: "first".into(),
            dirty: true,
        };
        let second = Record {
            revision: 2,
            text: "newer".into(),
            dirty: true,
        };
        store.write(account_chat, first).await.unwrap().unwrap();
        store
            .write(account_chat, second.clone())
            .await
            .unwrap()
            .unwrap();
        let cleared = store
            .replace(account_chat, 1, Record::default())
            .await
            .unwrap()
            .unwrap();
        assert!(!cleared);
        store.flush().await.unwrap();
        drop(store);

        let reopened = Store::start(root.clone()).unwrap();
        let loaded = reopened.read(account_chat).await.unwrap().unwrap().unwrap();
        assert_eq!(loaded.revision, second.revision);
        assert_eq!(loaded.text, second.text);
        assert!(reopened.read((234, 456)).await.unwrap().unwrap().is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
}
