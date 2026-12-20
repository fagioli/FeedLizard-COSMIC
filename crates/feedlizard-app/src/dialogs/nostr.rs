use super::*;
use cosmic::iced::advanced::text::Wrapping;
use feedlizard_nostr_backup::DEFAULT_VISIBLE_SNAPSHOTS;

pub(super) enum Backup {
    Waiting(&'static str),
    Setup,
    Existing {
        key: Zeroizing<String>,
        visible: bool,
        invalid: bool,
    },
    Generated {
        key: Zeroizing<String>,
        public: String,
        visible: bool,
        saved: bool,
        copied: bool,
    },
    Manage(String),
    History {
        snapshots: Vec<SnapshotSummary>,
        older: bool,
    },
    Preview {
        date: String,
        subscriptions: usize,
        folders: usize,
        added: usize,
        duplicates: usize,
    },
    Remove,
}

fn date(seconds: i64) -> String {
    jiff::Timestamp::from_second(seconds)
        .ok()
        .map(|t| {
            t.to_zoned_datetime(jiff::tz::TimeZone::system())
                .strftime("%b %-d, %Y · %-I:%M:%S %p")
                .to_string()
        })
        .unwrap_or_else(|| "Unknown date".into())
}

fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

fn history(snapshots: &[SnapshotSummary], older: bool) -> Element<'static, Msg> {
    let mut list = w::Column::new().spacing(10);
    if snapshots.is_empty() {
        list = list.push(text::body("No backups were found for this key. Try again later or check the key on your other device."));
    } else {
        list = list.push(text::body(
            "Choose a backup to preview. Each relay may keep a different history.",
        ));
    }
    let limit = if older {
        snapshots.len()
    } else {
        DEFAULT_VISIBLE_SNAPSHOTS
    };
    for (index, snapshot) in snapshots.iter().take(limit).enumerate() {
        let mut title = date(snapshot.created_at);
        if index == 0 {
            title.push_str("  ·  Latest");
        }
        let name = format!("Preview backup from {title}");
        let summary = format!(
            "{} · {}",
            count(snapshot.subscriptions, "feed"),
            count(snapshot.folders, "folder")
        );
        let info = w::Column::new()
            .spacing(3)
            .width(Fill)
            .push(text::heading(title))
            .push(text::caption(summary.clone()));
        let row = w::Row::new()
            .spacing(8)
            .align_y(Alignment::Center)
            .push(info)
            .push(w::icon::from_name("go-next-symbolic").size(16));
        list = list.push(
            button::custom(row)
                .class(super::welcome::action_style(false))
                .name(name)
                .description(summary)
                .width(Fill)
                .padding(12)
                .on_press(Msg::Preview(index)),
        );
    }
    if snapshots.len() > limit {
        list = list.push(button::text("Show Older Backups").on_press(Msg::Older));
    }
    sheet(
        "Available Backups",
        list,
        if snapshots.is_empty() { 245.0 } else { 524.0 },
    )
    .secondary_action(close())
    .into()
}

impl Backup {
    pub(super) fn view(&self) -> Element<'_, Msg> {
        let relay_count = crate::nostr_worker::DEFAULT_RELAYS.len();
        match self {
            Self::Waiting(label) => w::dialog().title("Nostr Backup").body(*label)
                .secondary_action(close()).width(400.0).into(),
            Self::Setup => {
                let body = w::Column::new().spacing(14)
                    .push(text::body(format!("Send an encrypted copy of your feeds, folders and custom names to {relay_count} Nostr relays.")))
                    .push(text::body("A dedicated key keeps backups separate from your public identity. Relays can see your public key, the backup time and the event size."))
                    .push(button::suggested("Generate New Key").on_press(Msg::Generate))
                    .push(button::standard("Use Existing Key").on_press(Msg::Existing));
                sheet("Set Up Nostr Backup", body, 385.0).into()
            }
            Self::Existing { key, visible, invalid } => {
                let mut input = w::secure_input("nsec1…", key.as_str(), Some(Msg::Reveal), !*visible)
                    .id(field_id()).on_input(|input| Msg::KeyInput(Zeroizing::new(input)))
                    .on_submit(|_| Msg::Submit);
                if *invalid {
                    input = input.error("Check the private key and try again.");
                }
                let body = w::Column::new().spacing(12)
                    .push(text::body("Your private key stays on this computer in Linux Secret Service. Using your public identity can link it to your backups."))
                    .push(input)
                    .push(text::caption("Enter the private key for your backup, beginning with nsec1."));
                sheet("Use Existing Key", body, 302.0)
                    .primary_action(submit("Save Securely", key.trim().starts_with("nsec1"))).into()
            }
            Self::Generated { key, public, visible, saved, copied } => {
                let mut body = w::Column::new().spacing(12)
                    .push(text::body("Save your private key in a password manager. You’ll need it to restore your feeds on another computer. FeedLizard can’t recover a lost key."))
                    .push(text::heading("Private key"));
                body = body.push(text::monotext(if *visible { key.as_str() } else { "•••• •••• •••• ••••" })
                    .wrapping(Wrapping::WordOrGlyph))
                    .push(w::Row::new().spacing(8)
                        .push(button::standard(if *visible { "Hide" } else { "Reveal" }).on_press(Msg::Reveal))
                        .push(button::standard(if *copied { "Copied" } else { "Copy Key" }).on_press(Msg::CopyKey)))
                    .push(text::caption("Clipboard managers may keep a copy of this key."))
                    .push(w::divider::horizontal::light())
                    .push(text::heading("Public identity"))
                    .push(text::caption(public.as_str()).wrapping(Wrapping::WordOrGlyph))
                    .push(w::checkbox(*saved).label("I’ve saved my private key somewhere safe").on_toggle(Msg::Saved));
                sheet("Save Your Nostr Key", body, 518.0).primary_action(submit("Complete Setup", *saved)).into()
            }
            Self::Manage(public) => {
                let body = w::Column::new().spacing(12)
                    .push(text::heading("Backup identity"))
                    .push(text::caption(public.as_str()).wrapping(Wrapping::WordOrGlyph))
                    .push(text::body(format!("Each manual backup sends encrypted subscriptions, folders and custom names to {relay_count} relays. Keep your own copy since relays may remove older backups.")))
                    .push(button::standard("Restore from Nostr…").on_press(Msg::Restore))
                    .push(w::divider::horizontal::light())
                    .push(text::heading("Reading sync"))
                    .push(text::body("Merge read status, stars and positions for matching articles using this key. Send up to 160 recent changes encrypted. Relays see your public identity and timing and may keep events indefinitely."))
                    .push(button::standard("Sync Reading Now").on_press(Msg::SyncReading))
                    .push(button::text("Remove Key…").on_press(Msg::RemoveKey));
                sheet("Nostr Backup", body, 420.0).secondary_action(close())
                    .primary_action(button::suggested("Back Up Now").on_press(Msg::BackUp)).into()
            }
            Self::History { snapshots, older } => history(snapshots, *older),
            Self::Preview { date, subscriptions, folders, added, duplicates } => {
                let body = w::Column::new().spacing(12)
                    .push(text::heading(date.as_str()))
                    .push(text::body(format!("{} · {}", count(*subscriptions, "feed"), count(*folders, "folder"))))
                    .push(text::heading(format!("{} to add · {duplicates} already present", count(*added, "feed"))))
                    .push(text::body("Restore adds missing feeds with their folders and custom names. Your existing subscriptions stay unchanged."));
                sheet("Restore this backup?", body, 340.0).primary_action(submit("Restore", true)).into()
            }
            Self::Remove => w::dialog().title("Remove Nostr key?")
                .body("This disables backup and restore on this device. Relays may still hold your encrypted backups. You’ll need your saved key to access them again.")
                .width(426.0).secondary_action(button::standard("Cancel").on_press(Msg::Close))
                .primary_action(button::destructive("Remove Key").on_press(Msg::Submit)).into(),
        }
    }
}

impl Dialogs {
    pub(super) fn send_nostr(&mut self, command: Nostr) -> Vec<Effect> {
        let label = match command {
            Nostr::Status => "Checking your keyring…",
            Nostr::Generate => "Generating a private key…",
            Nostr::StoreGenerated(_) | Nostr::UseExisting(_) => {
                "Saving the key in Linux Secret Service…"
            }
            Nostr::FindRestore => "Checking relays for encrypted backups…",
            Nostr::SyncReading => "Syncing reading activity…",
            Nostr::BackUpNow => "Publishing the encrypted backup…",
            Nostr::PreviewRestore(_) => "Checking the backup against your library…",
            Nostr::ConfirmRestore => "Merging your subscriptions…",
            Nostr::RemoveKey => "Removing the key from this device…",
        };
        self.waiting_for_nostr = true;
        self.screen = Some(Screen::Backup(Backup::Waiting(label)));
        vec![Effect::Nostr(command)]
    }

    pub(super) fn backup_update(&mut self, msg: Msg) -> Vec<Effect> {
        let Some(Screen::Backup(backup)) = self.screen.as_mut() else {
            return vec![];
        };
        let command = match (msg, backup) {
            (Msg::Generate, Backup::Setup) => Nostr::Generate,
            (Msg::Existing, Backup::Setup) => {
                self.screen = Some(Screen::Backup(Backup::Existing {
                    key: Zeroizing::default(),
                    visible: false,
                    invalid: false,
                }));
                return vec![focus()];
            }
            (Msg::KeyInput(input), Backup::Existing { key, invalid, .. }) => {
                *invalid = false;
                *key = input;
                return vec![];
            }
            (Msg::Reveal, Backup::Existing { visible, .. } | Backup::Generated { visible, .. }) => {
                *visible = !*visible;
                return vec![];
            }
            (Msg::Saved(value), Backup::Generated { saved, .. }) => {
                *saved = value;
                return vec![];
            }
            (Msg::CopyKey, Backup::Generated { key, copied, .. }) => {
                *copied = true;
                return vec![Effect::Task(clipboard::write(key.as_str().to_owned()))];
            }
            (Msg::Submit, Backup::Existing { key, invalid, .. }) => {
                let value = key.trim();
                if !value.starts_with("nsec1")
                    || feedlizard_nostr_backup::validate_key(value).is_err()
                {
                    *invalid = true;
                    return vec![];
                }
                Nostr::UseExisting(value.to_owned())
            }
            (
                Msg::Submit,
                Backup::Generated {
                    key, saved: true, ..
                },
            ) => Nostr::StoreGenerated(std::mem::take(&mut **key)),
            (Msg::RemoveKey, Backup::Manage(_)) => {
                self.screen = Some(Screen::Backup(Backup::Remove));
                return vec![];
            }
            (Msg::Submit, Backup::Remove) => Nostr::RemoveKey,
            (Msg::Restore, Backup::Manage(_)) => Nostr::FindRestore,
            (Msg::SyncReading, Backup::Manage(_)) => Nostr::SyncReading,
            (Msg::BackUp, Backup::Manage(_)) => Nostr::BackUpNow,
            (Msg::Preview(index), Backup::History { snapshots, .. }) => {
                let Some(snapshot) = snapshots.get(index) else {
                    return vec![];
                };
                Nostr::PreviewRestore(snapshot.event_id.clone())
            }
            (Msg::Older, Backup::History { older, .. }) => {
                *older = true;
                return vec![];
            }
            (Msg::Submit, Backup::Preview { .. }) => Nostr::ConfirmRestore,
            _ => return vec![],
        };
        self.send_nostr(command)
    }

    pub fn nostr(&mut self, event: NostrEvent) -> Vec<Effect> {
        let showing = matches!(self.screen, Some(Screen::Backup(Backup::Waiting(_))));
        self.waiting_for_nostr = false;
        let mut effects = vec![];
        let next = match event {
            NostrEvent::Status(identity) => {
                Some(identity.map_or(Backup::Setup, |id| Backup::Manage(id.npub)))
            }
            NostrEvent::Generated { nsec, identity } => Some(Backup::Generated {
                key: Zeroizing::new(nsec),
                public: identity.npub,
                visible: false,
                saved: false,
                copied: false,
            }),
            NostrEvent::Configured(identity) => {
                effects.push(Effect::Toast("Nostr backup configured".into()));
                Some(Backup::Manage(identity.npub))
            }
            NostrEvent::RestoreHistory(snapshots) => Some(Backup::History {
                snapshots,
                older: false,
            }),
            NostrEvent::RestorePreview {
                created_at,
                subscriptions,
                folders,
                feeds_to_add,
                feeds_already_present,
            } => Some(Backup::Preview {
                date: date(created_at),
                subscriptions,
                folders,
                added: feeds_to_add,
                duplicates: feeds_already_present,
            }),
            NostrEvent::RestoreComplete { added, duplicates } => {
                effects.push(Effect::Storage(Storage::LoadNavigation));
                effects.push(Effect::Toast(format!(
                    "Restored {} · {duplicates} already present",
                    count(added, "feed")
                )));
                None
            }
            NostrEvent::Synced {
                applied,
                sent,
                confirmed,
                partial,
            } => {
                let status = if sent == 0 {
                    "Nothing to send".to_owned()
                } else if confirmed == 0 {
                    "Upload unconfirmed. Try again.".to_owned()
                } else {
                    format!("Sent {sent} to {confirmed} relays")
                };
                let caution = if partial {
                    " · Some relays unavailable"
                } else {
                    ""
                };
                effects.push(Effect::Toast(format!(
                    "Updated {applied} · {status}{caution}"
                )));
                None
            }
            NostrEvent::BackupComplete { successful, failed } => {
                let message = format!(
                    "{successful} of {} relays confirmed the encrypted backup",
                    successful + failed
                );
                effects.push(Effect::Toast(message));
                None
            }
            NostrEvent::KeyRemoved => {
                effects.push(Effect::Toast("Nostr key removed from this device".into()));
                None
            }
            NostrEvent::Error(error) => {
                effects.push(Effect::Toast(format!("Nostr backup · {error}")));
                None
            }
        };
        // If dismissed during I/O, do not reveal a late key or replace a
        // different dialog. Dropping the generated state wipes its secret.
        if showing {
            if let Some(next) = next {
                self.screen = Some(Screen::Backup(next));
            } else {
                self.dismiss();
            }
        }
        effects
    }
}
