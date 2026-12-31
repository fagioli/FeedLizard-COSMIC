use feedlizard_core::{identity::feed_id, opml};
use feedlizard_nostr_backup::{
    BackupSnapshot, KeyIdentity, RelayClient, SecureKeyStore, create_backup_event, generate_key,
};
use feedlizard_storage::Library;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender},
    thread,
};
use tokio::sync::mpsc as mailbox;

pub const DEFAULT_RELAYS: &[&str] = &[
    "wss://relay.damus.io",
    "wss://nos.lol",
    "wss://relay.primal.net",
    "wss://relay.nostr.net",
    "wss://relay.snort.social",
];

#[derive(Debug)]
pub enum Command {
    Status,
    Generate,
    StoreGenerated(String),
    UseExisting(String),
    BackUpNow,
    SyncReading,
    FindRestore,
    PreviewRestore(String),
    ConfirmRestore,
    RemoveKey,
}

#[derive(Debug)]
pub enum Event {
    Status(Option<KeyIdentity>),
    Generated {
        nsec: String,
        identity: KeyIdentity,
    },
    Configured(KeyIdentity),
    Synced {
        applied: usize,
        sent: usize,
        confirmed: usize,
        partial: bool,
    },
    BackupComplete {
        successful: usize,
        failed: usize,
    },
    RestoreHistory(Vec<SnapshotSummary>),
    RestorePreview {
        created_at: i64,
        subscriptions: usize,
        folders: usize,
        feeds_to_add: usize,
        feeds_already_present: usize,
    },
    RestoreComplete {
        added: usize,
        duplicates: usize,
    },
    KeyRemoved,
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotSummary {
    pub event_id: String,
    pub created_at: i64,
    pub subscriptions: usize,
    pub folders: usize,
}

#[derive(Clone)]
pub struct NostrWorker {
    sender: Sender<Command>,
}

impl NostrWorker {
    pub fn start(database_path: PathBuf) -> (Self, mailbox::UnboundedReceiver<Event>) {
        let (command_sender, command_receiver) = mpsc::channel();
        let (event_sender, event_receiver) = mailbox::unbounded_channel();
        thread::Builder::new()
            .name("feedlizard-nostr-backup".into())
            .spawn(move || run(database_path, command_receiver, event_sender))
            .expect("Nostr backup worker starts");
        (
            Self {
                sender: command_sender,
            },
            event_receiver,
        )
    }

    pub fn send(&self, command: Command) {
        let _ = self.sender.send(command);
    }
}

fn run(
    database_path: PathBuf,
    commands: Receiver<Command>,
    events: mailbox::UnboundedSender<Event>,
) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            let _ = events.send(Event::Error(error.to_string()));
            return;
        }
    };
    let mut history: HashMap<String, BackupSnapshot> = HashMap::new();
    let mut pending_restore: Option<String> = None;
    while let Ok(command) = commands.recv() {
        let event = runtime.block_on(handle(
            &database_path,
            &mut history,
            &mut pending_restore,
            command,
        ));
        let _ = events.send(event.unwrap_or_else(Event::Error));
    }
}

async fn handle(
    database_path: &PathBuf,
    history: &mut HashMap<String, BackupSnapshot>,
    pending_restore: &mut Option<String>,
    command: Command,
) -> Result<Event, String> {
    // A confirmation is valid only immediately after a successful preview.
    if !matches!(command, Command::ConfirmRestore) {
        *pending_restore = None;
    }
    if !matches!(command, Command::PreviewRestore(_)) {
        history.clear();
    }
    match command {
        Command::Status => {
            let store = SecureKeyStore::open()
                .await
                .map_err(|error| error.to_string())?;
            store
                .identity()
                .await
                .map(Event::Status)
                .map_err(|error| error.to_string())
        }
        Command::Generate => generate_key()
            .map(|generated| Event::Generated {
                nsec: generated.nsec,
                identity: generated.identity,
            })
            .map_err(|error| error.to_string()),
        Command::StoreGenerated(nsec) | Command::UseExisting(nsec) => {
            let store = SecureKeyStore::open()
                .await
                .map_err(|error| error.to_string())?;
            store
                .store(&nsec)
                .await
                .map(Event::Configured)
                .map_err(|error| error.to_string())
        }
        Command::SyncReading => {
            let store = SecureKeyStore::open().await.map_err(|e| e.to_string())?;
            let nsec = store.load().await.map_err(|e| e.to_string())?;
            let client = RelayClient::new(default_relays()).map_err(|e| e.to_string())?;
            let (incoming, partial) = client
                .fetch_reading(&nsec, unix_now())
                .await
                .map_err(|e| e.to_string())?;
            let (applied, outgoing) = {
                let mut db = Library::open(database_path).map_err(|e| e.to_string())?;
                let changed = db
                    .apply_changes(&incoming, unix_now())
                    .map_err(|e| e.to_string())?;
                (changed, db.recent_changes().map_err(|e| e.to_string())?)
            };
            let confirmed = if outgoing.is_empty() {
                0
            } else {
                let event =
                    feedlizard_nostr_backup::create_reading_event(&nsec, &outgoing, unix_now())
                        .map_err(|e| e.to_string())?;
                client
                    .publish(&event)
                    .await
                    .map_or(0, |res| res.successful_relays)
            };
            Ok(Event::Synced {
                applied,
                sent: outgoing.len(),
                confirmed,
                partial,
            })
        }
        Command::BackUpNow => {
            let store = SecureKeyStore::open()
                .await
                .map_err(|error| error.to_string())?;
            let nsec = store.load().await.map_err(|error| error.to_string())?;
            let library = Library::open(database_path).map_err(|error| error.to_string())?;
            let now = unix_now();
            let opml = library
                .subscription_backup()
                .map_err(|error| error.to_string())?;
            let event =
                create_backup_event(&nsec, &opml, now).map_err(|error| error.to_string())?;
            let client = RelayClient::new(default_relays()).map_err(|error| error.to_string())?;
            let result = client
                .publish(&event)
                .await
                .map_err(|error| error.to_string())?;
            Ok(Event::BackupComplete {
                successful: result.successful_relays,
                failed: result.failed_relays,
            })
        }
        Command::FindRestore => {
            let store = SecureKeyStore::open()
                .await
                .map_err(|error| error.to_string())?;
            let nsec = store.load().await.map_err(|error| error.to_string())?;
            let client = RelayClient::new(default_relays()).map_err(|error| error.to_string())?;
            let backups = match client.fetch_history(&nsec).await {
                Ok(backups) => backups,
                Err(feedlizard_nostr_backup::BackupError::NotFound) => Vec::new(),
                Err(error) => return Err(error.to_string()),
            };
            let summaries = backups
                .iter()
                .map(|backup| SnapshotSummary {
                    event_id: backup.event_id.clone(),
                    created_at: backup.created_at,
                    subscriptions: backup.feed_count,
                    folders: backup.folder_count,
                })
                .collect::<Vec<_>>();
            *history = backups
                .into_iter()
                .map(|backup| (backup.event_id.clone(), backup))
                .collect();
            Ok(Event::RestoreHistory(summaries))
        }
        Command::PreviewRestore(event_id) => {
            let backup = history
                .get(&event_id)
                .ok_or_else(|| "The selected backup is no longer available".to_owned())?;
            let parsed = opml::import_snapshot(&backup.opml).map_err(|error| error.to_string())?;
            let library = Library::open(database_path).map_err(|error| error.to_string())?;
            let existing = library
                .list_feeds()
                .map_err(|error| error.to_string())?
                .into_iter()
                .map(|feed| feed.stable_id)
                .collect::<std::collections::HashSet<_>>();
            let feeds_to_add = parsed
                .feeds
                .iter()
                .filter(|feed| !existing.contains(&feed_id(&feed.feed_url)))
                .count();
            let feeds_already_present = parsed.feeds.len().saturating_sub(feeds_to_add);
            *pending_restore = Some(backup.opml.clone());
            Ok(Event::RestorePreview {
                created_at: backup.created_at,
                subscriptions: parsed.feeds.len(),
                folders: backup.folder_count,
                feeds_to_add,
                feeds_already_present,
            })
        }
        Command::ConfirmRestore => {
            let opml = pending_restore
                .take()
                .ok_or_else(|| "No validated restore is pending".to_owned())?;
            let mut library = Library::open(database_path).map_err(|error| error.to_string())?;
            let stats = library
                .restore_opml(&opml, unix_now())
                .map_err(|error| error.to_string())?;
            Ok(Event::RestoreComplete {
                added: stats.feeds_added,
                duplicates: stats.duplicates,
            })
        }
        Command::RemoveKey => {
            let store = SecureKeyStore::open()
                .await
                .map_err(|error| error.to_string())?;
            store.remove().await.map_err(|error| error.to_string())?;
            Ok(Event::KeyRemoved)
        }
    }
}

fn default_relays() -> Vec<String> {
    DEFAULT_RELAYS
        .iter()
        .map(|relay| (*relay).to_owned())
        .collect()
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

#[test]
fn backup_and_restore_keep_five_distinct_secure_relays() {
    let urls = default_relays();
    let unique: std::collections::HashSet<_> = urls
        .iter()
        .map(|url| {
            let parsed = url::Url::parse(url).unwrap();
            assert_eq!(parsed.scheme(), "wss");
            parsed.host_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(unique.len(), urls.len());
    assert!((5..=feedlizard_nostr_backup::MAX_CONFIGURED_RELAYS).contains(&unique.len()));
    for original in ["relay.damus.io", "nos.lol", "relay.primal.net"] {
        assert!(unique.contains(original));
    }
}

#[tokio::test]
async fn restore_preview_counts_unique_additions_and_keeps_local_changes() {
    let dir = std::env::temp_dir().join(format!(
        "feedlizard-restore-{}-{}",
        std::process::id(),
        unix_now()
    ));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("test.db");
    let mut local = Library::open(&path).unwrap();
    local.import_opml("<opml><body><outline text='My folder'><outline text='Local' xmlUrl='https://local.example/feed/'/></outline></body></opml>", 1).unwrap();
    let opml = "<opml><body><outline text='Old folder'><outline text='Old' xmlUrl='https://local.example/feed'/></outline><outline text='New' xmlUrl='https://new.example/feed'/><outline text='Copy' xmlUrl='https://new.example/feed/'/></body></opml>";
    let snapshot = BackupSnapshot {
        event_id: "test".into(),
        created_at: 1,
        opml: opml.into(),
        feed_count: 3,
        folder_count: 1,
        source_relays: vec![],
    };
    let mut history = HashMap::from([(snapshot.event_id.clone(), snapshot)]);
    let mut pending = None;
    let preview = handle(
        &path,
        &mut history,
        &mut pending,
        Command::PreviewRestore("test".into()),
    )
    .await
    .unwrap();
    let result = handle(&path, &mut history, &mut pending, Command::ConfirmRestore)
        .await
        .unwrap();
    let saved = local.feed(&feed_id("https://local.example/feed")).unwrap();
    let folders = local.list_folders().unwrap();
    drop(local);
    std::fs::remove_dir_all(dir).unwrap();
    assert!(
        matches!(
            preview,
            Event::RestorePreview {
                feeds_to_add: 1,
                feeds_already_present: 1,
                ..
            }
        ),
        "{preview:?}"
    );
    assert!(
        matches!(
            result,
            Event::RestoreComplete {
                added: 1,
                duplicates: 1
            }
        ),
        "{result:?}"
    );
    assert_eq!(saved.fetch_url, "https://local.example/feed/");
    assert_eq!(folders.len(), 1);
    assert_eq!(saved.folder_id, Some(folders[0].id));
}
