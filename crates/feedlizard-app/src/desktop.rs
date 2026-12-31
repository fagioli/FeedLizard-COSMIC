//! XDG paths and the single-instance launcher used by desktop actions, file
//! managers and the command line. A secondary process resolves its own paths.
use std::{
    env, io,
    path::{Path, PathBuf},
};
use tokio::sync::mpsc::UnboundedSender;
use url::Url;
use zbus::{Connection, fdo};

pub use feedlizard_integration::APP_ID as ID;
const PATH: &str = "/io/github/feedlizard/FeedLizard";
const INTERFACE: &str = "io.github.feedlizard.FeedLizard.Launcher1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    Activate(Option<String>),
    Unread,
    Starred,
    AddFeed,
    Quit,
    File(PathBuf),
    Subscribe(String),
    ReviewFeed(String),
}

impl Launch {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "--unread" => Ok(Self::Unread),
            "--starred" => Ok(Self::Starred),
            "--add-feed" => Ok(Self::AddFeed),
            "--quit" => Ok(Self::Quit),
            _ => {
                let url = Url::parse(value).map_err(|_| "Could not open the feed address.")?;
                match url.scheme() {
                    "feedlizard" => browser_feed(value)
                        .map(Self::ReviewFeed)
                        .ok_or_else(|| "Invalid FeedLizard subscription link.".into()),
                    "file" => url
                        .to_file_path()
                        .map(Self::File)
                        .map_err(|_| "A local file is required.".into()),
                    "https" | "http" if url.host().is_some() => {
                        Ok(Self::Subscribe(value.to_owned()))
                    }
                    _ => Err("Open a local file or a web feed.".into()),
                }
            }
        }
    }
}

// An arbitrary web page can invoke this handler. Never forward a nested
// command, file path or a URL to the automatic CLI subscription path.
fn browser_feed(input: &str) -> Option<String> {
    if input.len() > 32768 || input.chars().any(char::is_control) {
        return None;
    }
    let query = input.strip_prefix("feedlizard://subscribe?")?;
    if query.contains(['#', '&'])
        || !query.starts_with("url=")
        || query.as_bytes().iter().enumerate().any(|(i, b)| {
            *b == b'%'
                && !query
                    .as_bytes()
                    .get(i + 1..i + 3)
                    .is_some_and(|pair| pair.iter().all(u8::is_ascii_hexdigit))
        })
    {
        return None;
    }
    let (_, raw) = url::form_urlencoded::parse(query.as_bytes()).next()?;
    if raw.len() > 8192
        || raw.contains(['\\', '\u{fffd}'])
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
        || !raw.starts_with("https://") && !raw.starts_with("http://")
    {
        return None;
    }
    let mut url = Url::parse(&raw).ok()?;
    if !url.has_host() || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    url.set_fragment(None);
    Some(url.into())
}

fn arguments(
    args: impl IntoIterator<Item = std::ffi::OsString>,
    cwd: &Path,
) -> Result<Vec<String>, String> {
    let mut literal = false;
    let mut out = Vec::new();
    for arg in args {
        if !literal && arg == "--" {
            literal = true;
            continue;
        }
        if !literal
            && let Some(v) = arg.to_str()
            && (v.starts_with('-') || Url::parse(v).is_ok())
        {
            Launch::parse(v)?;
            out.push(v.to_owned());
        } else {
            out.push(
                Url::from_file_path(cwd.join(arg))
                    .map_err(|_| "Invalid file path.")?
                    .to_string(),
            );
        }
    }
    validate_batch(&out)?;
    Ok(out)
}

fn validate_batch(args: &[String]) -> Result<(), String> {
    if args.len() > 1 && args.iter().any(|arg| arg == "--quit") {
        return Err("Use --quit on its own.".into());
    }
    Ok(())
}

struct Launcher(UnboundedSender<Launch>);

#[zbus::interface(name = "io.github.feedlizard.FeedLizard.Launcher1")]
impl Launcher {
    fn activate_window(&self, token: String) -> fdo::Result<()> {
        if token.is_empty() || token.len() > 4096 {
            return Err(fdo::Error::InvalidArgs("Invalid activation token".into()));
        }
        self.0
            .send(Launch::Activate(Some(token)))
            .map_err(|_| fdo::Error::Failed("Reader closed".into()))
    }

    fn activate(&self, args: Vec<String>) -> fdo::Result<()> {
        validate_batch(&args).map_err(fdo::Error::InvalidArgs)?;
        let actions = args
            .iter()
            .map(|arg| Launch::parse(arg))
            .collect::<Result<Vec<_>, _>>()
            .map_err(fdo::Error::InvalidArgs)?;
        let send = |action| {
            self.0
                .send(action)
                .map_err(|_| fdo::Error::Failed("Reader closed".into()))
        };
        if actions.is_empty() {
            return send(Launch::Activate(None));
        }
        for action in actions {
            send(action)?
        }
        Ok(())
    }
}

pub enum Instance {
    Primary(Option<Connection>),
    Forwarded,
}

pub async fn start(
    sender: UnboundedSender<Launch>,
) -> Result<Instance, Box<dyn std::error::Error>> {
    let args = arguments(env::args_os().skip(1), &env::current_dir()?)?;
    let quitting = args.first().is_some_and(|arg| arg == "--quit");
    let service = Launcher(sender.clone());
    let connection = match Connection::session().await {
        Ok(connection) => {
            connection.object_server().at(PATH, service).await?;
            // Default zbus flags allow a second instance to take over the name.
            match connection
                .request_name_with_flags(ID, fdo::RequestNameFlags::DoNotQueue.into())
                .await
            {
                Ok(_) => Some(connection),
                Err(zbus::Error::NameTaken) => {
                    let proxy = zbus::Proxy::new(&connection, ID, PATH, INTERFACE).await?;
                    proxy.call::<_, _, ()>("Activate", &(args,)).await?;
                    // The compositor grants focus to the process started by Firefox.
                    // Pass that grant once to the window owner, separately from the
                    // arguments so an older reader can still handle the request.
                    if !quitting
                        && let Ok(token) = env::var("XDG_ACTIVATION_TOKEN")
                        && !token.is_empty()
                        && token.len() <= 4096
                    {
                        let _ = proxy.call_noreply("ActivateWindow", &(token,)).await;
                    }
                    return Ok(Instance::Forwarded);
                }
                Err(error) => return Err(error.into()),
            }
        }
        Err(err) => {
            eprintln!(
                "Session bus unavailable. Desktop actions will be local to this process. {err}"
            );
            None
        }
    };
    if quitting {
        return Ok(Instance::Forwarded);
    }
    for arg in args {
        sender.send(Launch::parse(&arg)?)?;
    }
    Ok(Instance::Primary(connection))
}

pub async fn open_link(address: String) -> Result<(), String> {
    let parsed = Url::parse(&address).map_err(|_| "Invalid article link.")?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host().is_none() {
        return Err("Only web links can be opened.".into());
    }
    let uri = ashpd::Uri::parse(parsed.as_str()).map_err(|_| "Invalid article link.")?;
    match ashpd::desktop::open_uri::OpenFileRequest::default()
        .send_uri(&uri)
        .await
    {
        Ok(request) => request.response().map_err(|e| e.to_string()),
        Err(_) if !Path::new("/.flatpak-info").exists() => tokio::task::spawn_blocking(move || {
            let result = std::process::Command::new("xdg-open")
                .arg(uri.as_str())
                .status();
            if result.is_ok_and(|s| s.success()) {
                Ok(())
            } else {
                Err("Couldn’t launch your browser.".to_owned())
            }
        })
        .await
        .map_err(|e| e.to_string())?,
        Err(e) => Err(e.to_string()),
    }
}

pub fn database() -> PathBuf {
    env::var_os("FEEDLIZARD_DB_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs::data_local_dir()
                .unwrap_or_default()
                .join("feedlizard/library.sqlite3")
        })
}

pub fn image_cache() -> PathBuf {
    dirs::cache_dir()
        .unwrap_or_default()
        .join("feedlizard/images")
}

#[derive(Debug)]
pub struct Preferences {
    dir: PathBuf,
    pub cache_images: bool,
    pub retry_offline: bool,
    pub favorite_alerts: bool,
    pub keywords: String,
    pub preview: bool,
    pub zoom: u16,
    pub style: crate::reading::ReaderStyle,
    pub appearance: u8,
    pub magazine: bool,
    pub refresh_minutes: u32,
}

pub fn portable_backup(
    restore: bool,
    path: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    use feedlizard_storage::{Library, SCHEMA_VERSION};
    use std::{fs, io::Write};
    let dest = database();
    let prefs = Preferences::load();
    if !restore {
        Library::open_read_only(dest)?.snapshot(path, &prefs.snapshot())?;
        return Ok(());
    }
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut file = dest.as_os_str().to_owned();
        file.push(suffix);
        if std::path::Path::new(&file).try_exists()? {
            return Err(
                "Restore requires a fresh library. Your existing library was left intact.".into(),
            );
        }
    }
    fs::create_dir_all(parent)?;
    let mut stage = tempfile::NamedTempFile::new_in(parent)?;
    std::io::copy(&mut fs::File::open(path)?, stage.as_file_mut())?;
    stage.as_file().sync_all()?;
    let values = {
        let db = Library::open_read_only(stage.path())?;
        // Schema 9 introduced portable backups. The first normal library
        // open migrates the restored copy and leaves the source untouched.
        if !(9..=SCHEMA_VERSION).contains(&db.schema_version()?) {
            return Err("Incompatible backup version".into());
        }
        db.integrity_check()?;
        let raw = db
            .setting("preferences")?
            .ok_or("Missing FeedLizard backup preferences")?;
        let values: std::collections::BTreeMap<String, String> = serde_json::from_str(&raw)?;
        if values
            .iter()
            .any(|(k, v)| !PREF_FILES.contains(&k.as_str()) || v.len() > 4096)
        {
            return Err("Invalid backup preferences".into());
        }
        values
    };
    fs::create_dir_all(&prefs.dir)?;
    let mut settings = Vec::new();
    for (name, value) in values {
        let target = prefs.dir.join(name);
        if target.try_exists()? {
            continue;
        }
        let mut staged = tempfile::NamedTempFile::new_in(&prefs.dir)?;
        staged.write_all(value.as_bytes())?;
        staged.as_file().sync_all()?;
        settings.push((staged, target));
    }
    stage.persist_noclobber(dest)?;
    for (file, path) in settings {
        if file.persist_noclobber(path).is_err() {
            eprintln!("Library restored. An existing or unavailable preference was skipped.");
        }
    }
    Ok(())
}

const PREF_FILES: [&str; 10] = [
    "appearance",
    "article-layout",
    "reader-text-size",
    "reader-style",
    "refresh-minutes",
    "offline-images",
    "offline-retry",
    "favorite-alerts",
    "alert-terms",
    "panel-previews",
];
impl Preferences {
    pub fn load() -> Self {
        Self::at(dirs::config_dir().unwrap_or_default().join("feedlizard"))
    }
    fn at(dir: PathBuf) -> Self {
        let read = |k: &str| {
            std::fs::read_to_string(dir.join(k))
                .unwrap_or_default()
                .trim()
                .to_owned()
        };
        let zoom = read("reader-text-size")
            .parse::<u16>()
            .unwrap_or(100)
            .clamp(80, 160);
        let refresh_minutes = read("refresh-minutes")
            .parse()
            .ok()
            .filter(|m| [0, 15, 30, 60, 120].contains(m))
            .unwrap_or(0);
        let appearance = match read("appearance").as_str() {
            "light" => 1,
            "dark" => 2,
            "light-hc" => 3,
            "dark-hc" => 4,
            _ => 0,
        };
        Self {
            style: crate::reading::ReaderStyle::parse(&read("reader-style")),
            cache_images: read("offline-images") == "true",
            retry_offline: read("offline-retry") != "false",
            favorite_alerts: read("favorite-alerts") == "true",
            keywords: read("alert-terms"),
            preview: read("panel-previews") == "true",
            magazine: read("article-layout") == "magazine",
            dir,
            zoom,
            appearance,
            refresh_minutes,
        }
    }
    pub fn snapshot(&self) -> String {
        let mut values = std::collections::BTreeMap::new();
        for name in PREF_FILES {
            if let Ok(s) = std::fs::read_to_string(self.dir.join(name)) {
                values.insert(name, s);
            }
        }
        serde_json::to_string(&values).unwrap_or_default()
    }
    pub fn theme(&self) -> cosmic::Theme {
        match self.appearance {
            1 => cosmic::Theme::light(),
            2 => cosmic::Theme::dark(),
            3 => cosmic::Theme::light_hc(),
            4 => cosmic::Theme::dark_hc(),
            _ => cosmic::theme::system_preference(),
        }
    }
    pub fn save(&self) -> io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let appearance = match self.appearance {
            1 => "light",
            2 => "dark",
            3 => "light-hc",
            4 => "dark-hc",
            _ => "system",
        };
        for (file, value) in [
            ("offline-images", self.cache_images.to_string()),
            ("offline-retry", self.retry_offline.to_string()),
            ("favorite-alerts", self.favorite_alerts.to_string()),
            ("alert-terms", self.keywords.clone()),
            ("panel-previews", self.preview.to_string()),
            ("appearance", appearance.to_owned()),
            (
                "article-layout",
                if self.magazine { "magazine" } else { "list" }.to_owned(),
            ),
            ("reader-text-size", self.zoom.to_string()),
            ("reader-style", self.style.encode()),
            ("refresh-minutes", self.refresh_minutes.to_string()),
        ] {
            use std::io::Write;
            let mut temp = tempfile::NamedTempFile::new_in(&self.dir)?;
            writeln!(temp, "{value}")?;
            temp.persist(self.dir.join(file)).map_err(|err| err.error)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn browser_links_require_review_and_preserve_nested_queries() {
        let url = "https://example.org/news%20feed?one=a+b&token=%2Fone%3D";
        let link = format!(
            "feedlizard://subscribe?{}",
            url::form_urlencoded::Serializer::new(String::new())
                .append_pair("url", url)
                .finish()
        );
        assert_eq!(
            Launch::parse(&link).unwrap(),
            Launch::ReviewFeed(url.into())
        );
        assert_eq!(Launch::parse(url).unwrap(), Launch::Subscribe(url.into()));
        for bad in [
            "feedlizard://quit?url=https://example.org",
            "feedlizard://subscribe?url=--quit",
            "feedlizard://subscribe?url=file:///etc/passwd",
            "feedlizard://subscribe?url=javascript:alert(1)",
            "feedlizard://subscribe?url=https://a:b@host/test",
            "feedlizard://subscribe?url=https://host&url=http://other",
            "feedlizard://subscribe?url=https://host%0A",
            "feedlizard://subscribe?url=https://host#x",
            "feedlizard://subscribe?url=https://host/%zz",
            "feedlizard://subscribe?url=feedlizard://subscribe",
        ] {
            assert!(Launch::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn secondary_launch_resolves_space_and_percent_before_forwarding() {
        let args = arguments(
            ["a 100% file.opml".into(), "--starred".into()],
            Path::new("/tmp"),
        )
        .unwrap();
        assert_eq!(
            Launch::parse(&args[0]).unwrap(),
            Launch::File("/tmp/a 100% file.opml".into())
        );
        assert_eq!(Launch::parse(&args[1]).unwrap(), Launch::Starred);
        assert!(Launch::parse("javascript:alert(1)").is_err());
        assert!(Launch::parse("file://example.org/x").is_err());
        assert!(arguments(["--quit".into(), "--unread".into()], Path::new("/tmp")).is_err());
    }

    #[test]
    fn forwarded_focus_keeps_the_subscription_review_separate() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let launcher = Launcher(tx);
        for bad in [String::new(), "x".repeat(4097)] {
            assert!(launcher.activate_window(bad).is_err());
        }
        launcher
            .activate(vec![
                "feedlizard://subscribe?url=https%3A%2F%2Fexample.org%2Frss".into(),
            ])
            .unwrap();
        launcher.activate_window("test".into()).unwrap();
        assert_eq!(
            rx.try_recv(),
            Ok(Launch::ReviewFeed("https://example.org/rss".into()))
        );
        assert_eq!(rx.try_recv(), Ok(Launch::Activate(Some("test".into()))));
        assert!(rx.is_empty());
    }

    #[test]
    fn launcher_rejects_mixed_quit_before_forwarding_any_action() {
        use tokio::sync::mpsc::{self, error::TryRecvError};

        let (tx, mut rx) = mpsc::unbounded_channel();
        let launcher = Launcher(tx);
        for args in [["--quit", "--starred"], ["--unread", "--quit"]] {
            assert!(matches!(
                launcher.activate(args.into_iter().map(String::from).collect()),
                Err(fdo::Error::InvalidArgs(_))
            ));
            assert_eq!(rx.try_recv(), Err(TryRecvError::Empty));
        }
        launcher.activate(vec!["--quit".into()]).unwrap();
        assert_eq!(rx.try_recv(), Ok(Launch::Quit));
    }

    #[test]
    fn high_contrast_settings_survive_restart() {
        let dir = tempfile::tempdir().unwrap();
        for (setting, dark) in [(3, false), (4, true)] {
            let mut prefs = Preferences::at(dir.path().to_owned());
            prefs.appearance = setting;
            prefs.save().unwrap();
            let restored = Preferences::at(dir.path().to_owned());
            assert_eq!(restored.appearance, setting);
            assert!(restored.theme().theme_type.is_high_contrast());
            assert_eq!(restored.theme().theme_type.is_dark(), dark);
        }
    }

    #[test]
    fn preferences_roundtrip_and_bound_corrupt_values() {
        let path = std::env::temp_dir().join(format!("feedlizard-prefs-{}", std::process::id()));
        let mut p = Preferences::at(path.clone());
        assert!(!p.magazine);
        p.magazine = true;
        p.appearance = 1;
        p.zoom = 115;
        p.style = crate::reading::ReaderStyle::parse("serif sepia relaxed compact");
        assert!(!p.cache_images && !p.preview && !p.favorite_alerts && p.retry_offline);
        p.cache_images = true;
        p.preview = true;
        p.favorite_alerts = true;
        p.keywords = "Linux, fedora".into();
        p.retry_offline = false;
        p.refresh_minutes = 30;
        p.save().unwrap();
        let p = Preferences::at(path.clone());
        assert_eq!((p.zoom, p.appearance, p.refresh_minutes), (115, 1, 30));
        assert!(p.magazine);
        assert!(p.cache_images && p.preview && p.favorite_alerts && !p.retry_offline);
        assert_eq!(p.keywords, "Linux, fedora");
        assert!(!p.snapshot().contains("nsec"));
        std::fs::write(path.join("article-layout"), "unknown").unwrap();
        assert_eq!(p.style.encode(), "serif sepia relaxed compact");
        std::fs::write(path.join("reader-text-size"), "900").unwrap();
        std::fs::write(path.join("refresh-minutes"), "1").unwrap();
        let p = Preferences::at(path.clone());
        assert!(!p.magazine);
        assert_eq!((p.zoom, p.refresh_minutes), (160, 0));
        std::fs::remove_dir_all(path).unwrap();
    }
}
