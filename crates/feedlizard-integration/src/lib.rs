#[cfg(feature = "service")]
use feedlizard_storage::Library;
use serde::{Deserialize, Serialize};
#[cfg(feature = "service")]
use std::{
    path::{Path, PathBuf},
    thread,
};
#[cfg(feature = "service")]
use thiserror::Error;
#[cfg(feature = "service")]
use tokio::sync::mpsc;
#[cfg(feature = "service")]
use zbus::{Connection, fdo, object_server::SignalEmitter};

// Bus destinations follow the desktop ID. Object paths and interface
// names are independent protocol identifiers and cannot contain a dash.
pub const APP_ID: &str = "io.github.fagioli.FeedLizard-COSMIC";
pub const SERVICE_NAME: &str = "io.github.fagioli.FeedLizard-COSMIC.Integration";
pub const OBJECT_PATH: &str = "/io/github/feedlizard/FeedLizard/Integration";
pub const INTERFACE_NAME: &str = "io.github.feedlizard.FeedLizard.Integration1";
pub const SUMMARY_LIMIT: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnreadFolder {
    pub id: i64,
    pub name: String,
    pub unread: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntegrationState {
    pub protocol_version: u16,
    #[serde(default)]
    pub headlines: Vec<String>,
    #[serde(default)]
    pub refreshing: bool,
    #[serde(default)]
    pub supports_later: bool,
    pub total_unread: i64,
    pub folders: Vec<UnreadFolder>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntegrationAction {
    ActivateWindow(String),
    OpenFeedLizard,
    OpenUnread,
    OpenLater,
    OpenFolder(i64),
    Refresh,
}

#[cfg(feature = "service")]
#[derive(Debug, Error)]
pub enum IntegrationError {
    #[error("integration storage failed: {0}")]
    Storage(String),
    #[error("integration service failed: {0}")]
    Service(String),
}

#[cfg(feature = "service")]
pub fn read_state(path: &Path) -> Result<IntegrationState, IntegrationError> {
    panel_state(path, 0)
}

#[cfg(feature = "service")]
fn panel_state(path: &Path, flags: u8) -> Result<IntegrationState, IntegrationError> {
    let library = Library::open_read_only(path)
        .map_err(|error| IntegrationError::Storage(error.to_string()))?;
    let (total_unread, summary) = library
        .unread_snapshot(SUMMARY_LIMIT)
        .map_err(|error| IntegrationError::Storage(error.to_string()))?;
    let folders = summary
        .into_iter()
        .map(|folder| UnreadFolder {
            id: folder.folder_id,
            name: folder.folder_name,
            unread: folder.unread,
        })
        .collect();
    let headlines = if flags & 1 != 0 {
        library
            .article_page(feedlizard_storage::ArticleScope::Unread, 3, None)
            .map_err(|e| IntegrationError::Storage(e.to_string()))?
            .items
            .into_iter()
            .map(|a| {
                a.title
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(72)
                    .collect()
            })
            .collect()
    } else {
        vec![]
    };
    Ok(IntegrationState {
        headlines,
        refreshing: flags & 2 != 0,
        supports_later: true,
        protocol_version: 1,
        total_unread,
        folders,
    })
}

#[cfg(feature = "service")]
pub fn state_json(path: &Path) -> Result<String, IntegrationError> {
    serde_json::to_string(&read_state(path)?)
        .map_err(|error| IntegrationError::Service(error.to_string()))
}

#[cfg(feature = "service")]
type Flags = std::sync::Arc<std::sync::atomic::AtomicU8>;
#[cfg(feature = "service")]
fn panel_json(path: &Path, flags: &Flags) -> Result<String, IntegrationError> {
    serde_json::to_string(&panel_state(
        path,
        flags.load(std::sync::atomic::Ordering::Acquire),
    )?)
    .map_err(|e| IntegrationError::Service(e.to_string()))
}
#[cfg(feature = "service")]
struct IntegrationInterface {
    flags: Flags,
    database_path: PathBuf,
    actions: mpsc::UnboundedSender<IntegrationAction>,
}

#[cfg(feature = "service")]
#[zbus::interface(name = "io.github.feedlizard.FeedLizard.Integration1")]
impl IntegrationInterface {
    fn get_unread_state(&self) -> fdo::Result<String> {
        panel_json(&self.database_path, &self.flags)
            .map_err(|error| fdo::Error::Failed(error.to_string()))
    }

    fn activate_window(&self, token: String) -> fdo::Result<()> {
        if token.is_empty() || token.len() > 4096 {
            return Err(fdo::Error::InvalidArgs("Invalid activation token".into()));
        }
        self.send(IntegrationAction::ActivateWindow(token))
    }

    fn open_feed_lizard(&self) -> fdo::Result<()> {
        self.send(IntegrationAction::OpenFeedLizard)
    }

    fn open_read_later(&self) -> fdo::Result<()> {
        self.send(IntegrationAction::OpenLater)
    }
    fn open_unread(&self) -> fdo::Result<()> {
        self.send(IntegrationAction::OpenUnread)
    }

    fn open_folder(&self, folder_id: i64) -> fdo::Result<()> {
        if folder_id <= 0 {
            return Err(fdo::Error::InvalidArgs(
                "Expected a positive folder ID".into(),
            ));
        }
        // The panel's snapshot can outlive a folder. Validate against the
        // live library, even when the folder has left the top five.
        let folders = Library::open_read_only(&self.database_path)
            .and_then(|library| library.list_folders())
            .map_err(|_| fdo::Error::Failed("Could not check the folder".into()))?;
        if !folders.iter().any(|folder| folder.id == folder_id) {
            return Err(fdo::Error::InvalidArgs("Folder no longer exists".into()));
        }
        self.send(IntegrationAction::OpenFolder(folder_id))
    }

    fn refresh(&self) -> fdo::Result<()> {
        self.send(IntegrationAction::Refresh)
    }

    #[zbus(signal)]
    async fn unread_changed(emitter: &SignalEmitter<'_>, state: &str) -> zbus::Result<()>;
}

#[cfg(feature = "service")]
impl IntegrationInterface {
    fn send(&self, action: IntegrationAction) -> fdo::Result<()> {
        self.actions
            .send(action)
            .map_err(|_| fdo::Error::Failed("FeedLizard UI is unavailable".into()))
    }
}

#[cfg(feature = "service")]
#[derive(Clone)]
pub struct IntegrationHandle {
    flags: Flags,
    notifications: mpsc::Sender<()>,
}

#[cfg(feature = "service")]
impl IntegrationHandle {
    pub fn panel(&self, previews: bool, refreshing: bool) {
        self.flags.store(
            u8::from(previews) | (u8::from(refreshing) << 1),
            std::sync::atomic::Ordering::Release,
        );
        self.notify_unread_changed();
    }
    pub fn notify_unread_changed(&self) {
        let _ = self.notifications.try_send(());
    }
}

#[cfg(feature = "service")]
pub fn start_service(
    database_path: PathBuf,
    actions: mpsc::UnboundedSender<IntegrationAction>,
) -> Result<IntegrationHandle, IntegrationError> {
    let flags = Flags::default();
    let live = flags.clone();
    let (notifications, receiver) = mpsc::channel::<()>(1);
    thread::Builder::new()
        .name("feedlizard-integration".into())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("integration runtime starts");
            runtime.block_on(serve(live, database_path, actions, receiver));
        })
        .map_err(|error| IntegrationError::Service(error.to_string()))?;
    Ok(IntegrationHandle {
        flags,
        notifications,
    })
}

#[cfg(feature = "service")]
async fn register(interface: IntegrationInterface) -> zbus::Result<Connection> {
    let connection = Connection::session().await?;
    // The panel can call GetUnreadState as soon as the name appears.
    connection
        .object_server()
        .at(OBJECT_PATH, interface)
        .await?;
    connection
        .request_name_with_flags(SERVICE_NAME, fdo::RequestNameFlags::DoNotQueue.into())
        .await?;
    Ok(connection)
}

#[cfg(feature = "service")]
async fn serve(
    flags: Flags,
    database_path: PathBuf,
    actions: mpsc::UnboundedSender<IntegrationAction>,
    mut notifications: mpsc::Receiver<()>,
) {
    use tokio::time::{Duration, sleep, timeout};

    const INITIAL: Duration = Duration::from_millis(500);
    const MAXIMUM: Duration = Duration::from_secs(30);
    const DEADLINE: Duration = Duration::from_secs(5);
    let mut retry = INITIAL;
    while !notifications.is_closed() && !actions.is_closed() {
        let interface = IntegrationInterface {
            flags: flags.clone(),
            database_path: database_path.clone(),
            actions: actions.clone(),
        };
        if let Ok(Ok(connection)) = timeout(DEADLINE, register(interface)).await {
            let Ok(emitter) = SignalEmitter::new(&connection, OBJECT_PATH) else {
                return;
            };
            // Publish a fresh snapshot on each connection. If a read or send
            // failed, retry the latest state even without another UI event.
            let mut previous = None;
            while !notifications.is_closed() && !actions.is_closed() {
                let _ = notifications.try_recv();
                let delivered = match panel_json(&database_path, &flags) {
                    Ok(state) if previous.as_ref() == Some(&state) => true,
                    Ok(state) => {
                        let send = IntegrationInterface::unread_changed(&emitter, &state);
                        if matches!(timeout(DEADLINE, send).await, Ok(Ok(()))) {
                            previous = Some(state);
                            true
                        } else {
                            previous = None;
                            false
                        }
                    }
                    Err(_) => false,
                };
                if delivered {
                    retry = INITIAL;
                }
                tokio::select! {
                    _ = actions.closed() => return,
                    _ = connection.closed() => break,
                    event = notifications.recv(), if delivered => {
                        if event.is_none() {
                            return;
                        }
                    }
                    _ = sleep(retry), if !delivered => retry = (retry * 2).min(MAXIMUM),
                }
            }
        }
        // A session bus can restart, or a previous reader may still own the
        // name during startup. Do not queue for or take over another instance.
        tokio::select! {
            _ = actions.closed() => return,
            _ = sleep(retry) => retry = (retry * 2).min(MAXIMUM),
        }
    }
}

#[cfg(all(test, feature = "service"))]
mod tests {
    use super::*;
    use feedlizard_core::parser::FeedFormat;

    #[tokio::test]
    #[ignore = "requires dbus-run-session"]
    async fn service_recovers() {
        use std::{future::poll_fn, pin::Pin};
        use tokio::time::{Duration, timeout};
        use zbus::{Proxy, export::futures_core::Stream};

        const ISOLATED: &str = "FEEDLIZARD_SERVICE_PRIVATE_BUS";
        if std::env::var_os(ISOLATED).is_none() {
            let status = std::process::Command::new("dbus-run-session")
                .arg("--")
                .arg(std::env::current_exe().unwrap())
                .args(["--ignored", "--exact", "tests::service_recovers"])
                .env(ISOLATED, "1")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }

        timeout(Duration::from_secs(15), async {
            let bus = Connection::session().await.unwrap();
            bus.request_name_with_flags(SERVICE_NAME, fdo::RequestNameFlags::DoNotQueue.into())
                .await
                .unwrap();
            let daemon = fdo::DBusProxy::new(&bus).await.unwrap();
            let mut names = daemon.receive_name_owner_changed().await.unwrap();
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("library.sqlite3");
            let (actions, mut received) = mpsc::unbounded_channel();
            let handle = start_service(path.clone(), actions).unwrap();
            handle.notify_unread_changed();

            // Wait for the first contender to disconnect after failing to claim
            // our name. Releasing it now exercises retry without a timing guess.
            loop {
                let signal = poll_fn(|cx| Pin::new(&mut names).poll_next(cx))
                    .await
                    .unwrap();
                let args = signal.args().unwrap();
                if args.name().as_str().starts_with(':') && args.new_owner().is_none() {
                    break;
                }
            }
            bus.release_name(SERVICE_NAME).await.unwrap();
            loop {
                let signal = poll_fn(|cx| Pin::new(&mut names).poll_next(cx))
                    .await
                    .unwrap();
                let args = signal.args().unwrap();
                if args.name().as_str() == SERVICE_NAME && args.new_owner().is_some() {
                    break;
                }
            }
            let reader = Proxy::new(&bus, SERVICE_NAME, OBJECT_PATH, INTERFACE_NAME)
                .await
                .unwrap();
            reader.call::<_, _, ()>("OpenUnread", &()).await.unwrap();
            assert_eq!(received.recv().await, Some(IntegrationAction::OpenUnread));
            for invalid in [String::new(), "x".repeat(4097)] {
                assert!(
                    reader
                        .call::<_, _, ()>("ActivateWindow", &(invalid,))
                        .await
                        .is_err()
                );
            }
            reader
                .call::<_, _, ()>("ActivateWindow", &("test-token",))
                .await
                .unwrap();
            assert_eq!(
                received.recv().await,
                Some(IntegrationAction::ActivateWindow("test-token".into()))
            );

            // The initial read failed. Creating the library without sending
            // another notification must still deliver the pending update.
            let mut states = reader.receive_signal("UnreadChanged").await.unwrap();
            Library::open(&path).unwrap();
            let signal = poll_fn(|cx| Pin::new(&mut states).poll_next(cx))
                .await
                .unwrap();
            assert_eq!(
                signal.body().deserialize::<String>().unwrap(),
                state_json(&path).unwrap()
            );
            drop(handle);
            assert!(received.recv().await.is_none());
        })
        .await
        .expect("service recovery timed out");
    }

    #[test]
    fn open_folder_only_forwards_existing_positive_ids() {
        let temporary = tempfile::tempdir().unwrap();
        let path = temporary.path().join("library.sqlite3");
        let mut library = Library::open(&path).unwrap();
        let folder = library.create_folder("News", None, 1).unwrap();
        let (actions, mut received) = mpsc::unbounded_channel();
        let interface = IntegrationInterface {
            flags: Flags::default(),
            database_path: path,
            actions,
        };
        interface.open_read_later().unwrap();
        assert_eq!(received.try_recv().unwrap(), IntegrationAction::OpenLater);
        interface.open_folder(folder.id).unwrap();
        assert_eq!(
            received.try_recv().unwrap(),
            IntegrationAction::OpenFolder(folder.id)
        );

        library.delete_folder(folder.id).unwrap();
        // A popup may still have the old row after another folder was added.
        let replacement = library.create_folder("Science", None, 2).unwrap();
        for id in [i64::MIN, -1, 0, folder.id, i64::MAX] {
            assert!(matches!(
                interface.open_folder(id),
                Err(fdo::Error::InvalidArgs(_))
            ));
        }
        assert!(received.try_recv().is_err());
        interface.open_folder(replacement.id).unwrap();
        assert_eq!(
            received.try_recv().unwrap(),
            IntegrationAction::OpenFolder(replacement.id)
        );
    }

    #[test]
    fn state_is_bounded_and_contains_no_private_data() {
        let temporary = tempfile::tempdir().unwrap();
        let path = temporary.path().join("library.sqlite3");
        let mut library = Library::open(&path).unwrap();
        for index in 0..8 {
            let folder = library
                .create_folder(&format!("Folder {index}"), None, index)
                .unwrap();
            let url = format!("https://private-{index}.example/feed");
            let id = library
                .add_subscription(&url, "Private", FeedFormat::Rss, None, index)
                .unwrap();
            library.move_feed(&id, Some(folder.id), index).unwrap();
            let items = (0..=index)
                .map(|article| {
                    format!(
                        "<item><title>Article {article}</title><guid>{index}-{article}</guid></item>"
                    )
                })
                .collect::<String>();
            let document = format!(
                "<rss version=\"2.0\"><channel><title>Private</title><link>https://private-{index}.example</link>{items}</channel></rss>"
            );
            library.ingest_document(&url, &document, 100).unwrap();
        }
        drop(library);

        let state = read_state(&path).unwrap();
        assert_eq!(state.total_unread, 36);
        assert!(!state.refreshing && state.headlines.is_empty() && state.supports_later);
        let preview = panel_state(&path, 3).unwrap();
        assert!(preview.refreshing);
        assert_eq!(preview.headlines.len(), 3);
        assert!(preview.headlines.iter().all(|s| s.starts_with("Article ")));
        assert!(panel_state(&path, 2).unwrap().headlines.is_empty());
        assert_eq!(state.folders.len(), SUMMARY_LIMIT);
        assert_eq!(state.folders[0].name, "Folder 7");
        let json = state_json(&path).unwrap();
        assert!(!json.contains("private-"));
        assert!(!json.contains("sqlite"));
        assert!(!json.contains("nsec"));
    }

    #[test]
    fn empty_library_reports_zero() {
        let temporary = tempfile::tempdir().unwrap();
        let path = temporary.path().join("library.sqlite3");
        Library::open(&path).unwrap();
        assert_eq!(read_state(&path).unwrap().total_unread, 0);
    }

    #[test]
    fn large_counts_serialize_without_truncation() {
        let state = IntegrationState {
            headlines: vec![],
            refreshing: false,
            supports_later: true,
            protocol_version: 1,
            total_unread: 1_000_000,
            folders: vec![],
        };
        let encoded = serde_json::to_string(&state).unwrap();
        let decoded: IntegrationState = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.total_unread, 1_000_000);
    }
}
