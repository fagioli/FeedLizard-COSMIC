// SPDX-License-Identifier: MPL-2.0
//! The panel only talks to the reader's session service. Never log payloads,
//! method errors or command output: they may contain private library details.
use feedlizard_integration::{
    INTERFACE_NAME, IntegrationState, OBJECT_PATH, SERVICE_NAME, SUMMARY_LIMIT,
};
use futures_util::StreamExt;
use std::{process::Stdio, time::Duration};
use tokio::{
    process::Command,
    sync::mpsc::Sender,
    time::{sleep, timeout},
};
use zbus::{Connection, Proxy, fdo};

pub use feedlizard_integration::APP_ID;
const DEADLINE: Duration = Duration::from_secs(5);
const MAX_JSON: usize = 16 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Offline,
    Live(String, IntegrationState),
    Unavailable,
}

impl Status {
    pub fn owner(&self) -> Option<&str> {
        match self {
            Self::Live(name, _) => Some(name),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Launch,
    Open,
    Unread,
    Later,
    Folder(i64),
    Refresh,
}

fn parse(json: &str) -> Option<IntegrationState> {
    if json.len() > MAX_JSON {
        return None;
    }
    let state: IntegrationState = serde_json::from_str(json).ok()?;
    if state.headlines.len() > 3
        || state
            .headlines
            .iter()
            .any(|s| s.chars().count() > 72 || s.contains(char::is_control))
        || state.protocol_version != 1
        || state.total_unread < 0
        || state.folders.len() > SUMMARY_LIMIT
    {
        return None;
    }
    let mut remaining = state.total_unread;
    for (index, folder) in state.folders.iter().enumerate() {
        if folder.id <= 0
            || folder.unread <= 0
            || folder.unread > remaining
            || folder.name.trim().is_empty()
            || folder.name.chars().count() > 500
            || state.folders[..index].iter().any(|f| f.id == folder.id)
        {
            return None;
        }
        remaining -= folder.unread;
    }
    Some(state)
}

async fn publish(tx: &Sender<Status>, previous: &mut Option<Status>, value: Status) -> Option<()> {
    if previous.as_ref() != Some(&value) {
        tx.send(value.clone()).await.ok()?;
        *previous = Some(value);
    }
    Some(())
}

pub async fn watch(tx: Sender<Status>) {
    let mut previous = None;
    let mut retry = Duration::from_secs(1);
    loop {
        tokio::select! {
            _ = tx.closed() => return,
            _ = session(&tx, &mut previous) => {}
        }
        if previous != Some(Status::Unavailable) {
            retry = Duration::from_secs(1);
        }
        if publish(&tx, &mut previous, Status::Unavailable)
            .await
            .is_none()
        {
            return;
        }
        tokio::select! {
            _ = tx.closed() => return,
            _ = sleep(retry) => {}
        }
        retry = (retry * 2).min(Duration::from_secs(30));
    }
}

async fn session(tx: &Sender<Status>, previous: &mut Option<Status>) -> Option<()> {
    // Subscribe before resolving the initial owner so an app starting during
    // setup cannot be missed. An absent reader is a normal, idle state.
    let (connection, mut changes, mut owner) = timeout(DEADLINE, async {
        let connection = Connection::session().await.ok()?;
        let reader = Proxy::new(&connection, SERVICE_NAME, OBJECT_PATH, INTERFACE_NAME)
            .await
            .ok()?;
        let changes = reader.receive_owner_changed().await.ok()?;
        let bus = fdo::DBusProxy::new(&connection).await.ok()?;
        let owner = match bus.get_name_owner(reader.destination().clone()).await {
            Ok(name) => Some(name.to_string()),
            Err(fdo::Error::NameHasNoOwner(_)) => None,
            Err(_) => return None,
        };
        Some((connection, changes, owner))
    })
    .await
    .ok()??;

    loop {
        let next = if let Some(name) = owner.as_deref() {
            // An ownership change cancels the old subscription and any
            // outstanding snapshot, even if the old connection remains alive.
            tokio::select! {
                biased;
                next = changes.next() => next?,
                _ = follow(&connection, name, tx, previous) => return None,
            }
        } else {
            publish(tx, previous, Status::Offline).await?;
            changes.next().await?
        };
        owner = next.map(|name| name.to_string());
    }
}

async fn follow(
    connection: &Connection,
    owner: &str,
    tx: &Sender<Status>,
    previous: &mut Option<Status>,
) -> Option<()> {
    let (mut updates, mut message) = timeout(DEADLINE, async {
        let reader = Proxy::new(connection, owner, OBJECT_PATH, INTERFACE_NAME)
            .await
            .ok()?;
        let mut updates = reader.receive_signal("UnreadChanged").await.ok()?;
        // Signals contain complete snapshots. If one arrives mid-call, use it
        // immediately and discard the potentially older reply.
        let first = tokio::select! {
            biased;
            event = updates.next() => event?,
            reply = reader.call_method("GetUnreadState", &()) => reply.ok()?,
        };
        Some((updates, first))
    })
    .await
    .ok()??;
    loop {
        let state = parse(message.body().deserialize::<&str>().ok()?)?;
        publish(tx, previous, Status::Live(owner.to_owned(), state)).await?;
        message = updates.next().await?;
    }
}

async fn current_reader(owner: &str) -> zbus::Result<Proxy<'static>> {
    let connection = Connection::session().await?;
    // A folder ID belongs to the library that supplied it. Check ownership
    // and address that exact process, even if a replacement starts mid-call.
    let bus = fdo::DBusProxy::new(&connection).await?;
    let current = bus.get_name_owner(SERVICE_NAME.try_into()?).await?;
    if current.as_str() != owner {
        return Err(zbus::Error::Failure("Reader changed".into()));
    }
    Proxy::new(&connection, current, OBJECT_PATH, INTERFACE_NAME).await
}

// Activation is optional. A reader that predates this method still navigates.
pub async fn activate(owner: String, token: String) {
    let _ = timeout(DEADLINE, async {
        current_reader(&owner)
            .await?
            .call::<_, _, ()>("ActivateWindow", &(token,))
            .await
    })
    .await;
}

pub async fn invoke(action: Action, owner: Option<String>) -> Result<(), &'static str> {
    let method = match action {
        Action::Launch => return launch().await,
        Action::Open => "OpenFeedLizard",
        Action::Unread => "OpenUnread",
        Action::Later => "OpenReadLater",
        Action::Folder(id) if id <= 0 => return Err("Invalid folder"),
        Action::Folder(_) => "OpenFolder",
        Action::Refresh => "Refresh",
    };
    let owner = owner.ok_or("Open FeedLizard first.")?;
    timeout(DEADLINE, async {
        let reader = current_reader(&owner).await?;
        if let Action::Folder(id) = action {
            reader.call::<_, _, ()>(method, &(id,)).await
        } else {
            reader.call::<_, _, ()>(method, &()).await
        }
    })
    .await
    .map_err(|_| "FeedLizard did not respond")?
    .map_err(|err| match (action, err) {
        (Action::Folder(_), zbus::Error::MethodError(name, _, _))
            if name.as_str() == "org.freedesktop.DBus.Error.UnknownMethod" =>
        {
            "Update FeedLizard to open folders."
        }
        (Action::Folder(_), zbus::Error::MethodError(name, _, _))
            if name.as_str() == "org.freedesktop.DBus.Error.InvalidArgs" =>
        {
            "This folder is no longer available."
        }
        _ => "Could not contact FeedLizard.",
    })
}

fn command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env_remove("WAYLAND_SOCKET")
        .env_remove("X_PRIVILEGED_WAYLAND_SOCKET")
        .env_remove("XDG_ACTIVATION_TOKEN")
        .env_remove("DESKTOP_STARTUP_ID");
    for (key, _) in std::env::vars_os() {
        if key.as_encoded_bytes().starts_with(b"COSMIC_PANEL_") {
            cmd.env_remove(key);
        }
    }
    cmd
}

async fn launch() -> Result<(), &'static str> {
    // Use the installed desktop entry first, including Flatpak exports. No
    // string from the service is ever passed to a shell or command line.
    let mut desktop = command("gtk-launch");
    desktop.arg(APP_ID).kill_on_drop(true);
    if matches!(timeout(DEADLINE, desktop.status()).await, Ok(Ok(status)) if status.success()) {
        return Ok(());
    }
    for (program, args) in [("feedlizard", &[][..]), ("flatpak", &["run", APP_ID][..])] {
        let Ok(mut child) = command(program).args(args).spawn() else {
            continue;
        };
        match timeout(Duration::from_millis(350), child.wait()).await {
            Ok(Ok(status)) if status.success() => return Ok(()),
            Err(_) => {
                // Long-running applications outlive the panel action.
                tokio::spawn(async move {
                    let _ = child.wait().await;
                });
                return Ok(());
            }
            _ => continue,
        }
    }
    Err("Could not launch FeedLizard")
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &str =
        r#"{"protocol_version":1,"total_unread":8,"folders":[{"id":2,"name":"News","unread":5}]}"#;

    #[test]
    fn snapshots_are_bounded_and_versioned() {
        let old = parse(VALID).unwrap();
        assert_eq!(old.total_unread, 8);
        assert!(!old.supports_later && !old.refreshing && old.headlines.is_empty());
        let mut live = old;
        live.headlines = vec!["Preview".into(); 3];
        live.refreshing = true;
        live.supports_later = true;
        assert_eq!(
            parse(&serde_json::to_string(&live).unwrap()),
            Some(live.clone())
        );
        live.headlines.push("Extra".into());
        assert!(parse(&serde_json::to_string(&live).unwrap()).is_none());
        live.headlines = vec!["x".repeat(73)];
        assert!(parse(&serde_json::to_string(&live).unwrap()).is_none());
        assert!(parse(&VALID.replace("version\":1", "version\":2")).is_none());
        assert!(parse(&VALID.replace("News", &"a".repeat(501))).is_none());
        assert!(parse(&VALID.replace("News", &"a".repeat(MAX_JSON))).is_none());
        assert!(parse(&VALID.replace("id\":2", "id\":0")).is_none());
        assert!(parse(&VALID.replace("unread\":5", "unread\":9")).is_none());
        assert!(parse("invalid").is_none());
    }

    #[test]
    fn launch_drops_panel_socket_variables() {
        let cmd = command("feedlizard");
        for key in ["WAYLAND_SOCKET", "X_PRIVILEGED_WAYLAND_SOCKET"] {
            assert!(
                cmd.as_std()
                    .get_envs()
                    .any(|(k, v)| k == key && v.is_none())
            );
        }
    }

    #[tokio::test]
    async fn publish_coalesces_duplicates_and_clears_the_badge_when_offline() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        let mut last = None;
        let live = Status::Live(":1.5".into(), parse(VALID).unwrap());
        for state in [Status::Offline, live.clone(), live.clone(), Status::Offline] {
            publish(&tx, &mut last, state).await.unwrap();
        }
        assert_eq!(rx.try_recv().unwrap(), Status::Offline);
        assert_eq!(rx.try_recv().unwrap(), live);
        assert_eq!(rx.try_recv().unwrap(), Status::Offline);
        assert!(rx.try_recv().is_err());
    }

    struct Reader(Sender<i64>, Sender<String>);

    #[zbus::interface(name = "io.github.feedlizard.FeedLizard.Integration1")]
    impl Reader {
        fn get_unread_state(&self) -> String {
            VALID.into()
        }

        fn activate_window(&self, token: String) {
            self.1.try_send(token).unwrap();
        }

        fn open_read_later(&self) {
            self.0.try_send(-1).unwrap();
        }
        fn open_folder(&self, id: i64) {
            self.0.try_send(id).unwrap();
        }
    }

    async fn emit(reader: &Connection, state: &str) {
        reader
            .emit_signal(
                None::<&str>,
                OBJECT_PATH,
                INTERFACE_NAME,
                "UnreadChanged",
                &(state,),
            )
            .await
            .unwrap();
    }

    #[tokio::test]
    #[ignore = "requires dbus-run-session"]
    async fn reader_lifecycle() {
        // Always use a private bus, even when running the whole ignored suite.
        const ISOLATED: &str = "FEEDLIZARD_TEST_PRIVATE_BUS";
        if std::env::var_os(ISOLATED).is_none() {
            let status = Command::new("dbus-run-session")
                .arg("--")
                .arg(std::env::current_exe().unwrap())
                .args(["--ignored", "--exact", "bus::tests::reader_lifecycle"])
                .env(ISOLATED, "1")
                .status()
                .await
                .unwrap();
            assert!(status.success());
            return;
        }
        timeout(Duration::from_secs(15), async {
            let (tx, mut rx) = tokio::sync::mpsc::channel(4);
            let (actions, mut folders) = tokio::sync::mpsc::channel(1);
            let (tokens, mut received) = tokio::sync::mpsc::channel(1);
            let watcher = tokio::spawn(watch(tx));
            assert_eq!(rx.recv().await, Some(Status::Offline));
            let mut previous: Option<Connection> = None;
            for _ in 0..2 {
                let reader = Connection::session().await.unwrap();
                reader
                    .object_server()
                    .at(OBJECT_PATH, Reader(actions.clone(), tokens.clone()))
                    .await
                    .unwrap();
                reader.request_name(SERVICE_NAME).await.unwrap();
                let name = reader.unique_name().unwrap().to_string();
                assert_eq!(
                    rx.recv().await,
                    Some(Status::Live(name.clone(), parse(VALID).unwrap()))
                );
                invoke(Action::Folder(2), Some(name.clone())).await.unwrap();
                assert_eq!(folders.recv().await, Some(2));
                invoke(Action::Later, Some(name.clone())).await.unwrap();
                assert_eq!(folders.recv().await, Some(-1));
                activate(name.clone(), "activation".into()).await;
                assert_eq!(received.recv().await.as_deref(), Some("activation"));
                if let Some(old) = &previous {
                    let stale = old.unique_name().unwrap().to_string();
                    activate(stale.clone(), "stale".into()).await;
                    assert!(received.try_recv().is_err());
                    assert!(invoke(Action::Folder(2), Some(stale)).await.is_err());
                    assert!(folders.try_recv().is_err());
                    emit(old, &VALID.replace('8', "7")).await;
                }
                let changed = VALID.replace('8', "6");
                emit(&reader, &changed).await;
                assert_eq!(
                    rx.recv().await,
                    Some(Status::Live(name, parse(&changed).unwrap()))
                );
                reader.release_name(SERVICE_NAME).await.unwrap();
                assert_eq!(rx.recv().await, Some(Status::Offline));
                previous = Some(reader);
            }
            drop(rx);
            watcher.await.unwrap();
        })
        .await
        .expect("isolated session did not respond");
    }
}
