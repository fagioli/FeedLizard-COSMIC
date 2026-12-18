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
    Activate,
    Unread,
    Starred,
    AddFeed,
    Quit,
    File(PathBuf),
    Subscribe(String),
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
            return send(Launch::Activate);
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
    pub zoom: u16,
    pub style: crate::reading::ReaderStyle,
    pub appearance: u8,
    pub magazine: bool,
    pub refresh_minutes: u32,
}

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
            _ => 0,
        };
        Self {
            style: crate::reading::ReaderStyle::parse(&read("reader-style")),
            magazine: read("article-layout") == "magazine",
            dir,
            zoom,
            appearance,
            refresh_minutes,
        }
    }
    pub fn theme(&self) -> cosmic::Theme {
        match self.appearance {
            1 => cosmic::Theme::light(),
            2 => cosmic::Theme::dark(),
            _ => cosmic::theme::system_preference(),
        }
    }
    pub fn save(&self) -> io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let appearance = match self.appearance {
            1 => "light",
            2 => "dark",
            _ => "system",
        };
        for (file, value) in [
            ("appearance", appearance.to_owned()),
            (
                "article-layout",
                if self.magazine { "magazine" } else { "list" }.to_owned(),
            ),
            ("reader-text-size", self.zoom.to_string()),
            ("reader-style", self.style.encode()),
            ("refresh-minutes", self.refresh_minutes.to_string()),
        ] {
            let tmp = self.dir.join(format!(".{file}.{}", std::process::id()));
            std::fs::write(&tmp, format!("{value}\n"))?;
            std::fs::rename(&tmp, self.dir.join(file))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn preferences_roundtrip_and_bound_corrupt_values() {
        let path = std::env::temp_dir().join(format!("feedlizard-prefs-{}", std::process::id()));
        let mut p = Preferences::at(path.clone());
        assert!(!p.magazine);
        p.magazine = true;
        p.appearance = 1;
        p.zoom = 115;
        p.style = crate::reading::ReaderStyle::parse("serif sepia relaxed compact");
        p.refresh_minutes = 30;
        p.save().unwrap();
        let p = Preferences::at(path.clone());
        assert_eq!((p.zoom, p.appearance, p.refresh_minutes), (115, 1, 30));
        assert!(p.magazine);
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
