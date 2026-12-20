use super::*;

fn send(dialogs: &mut Dialogs, msg: Msg) -> Vec<Effect> {
    dialogs.update(msg, &[], &[])
}

#[test]
fn unresolved_import_keeps_document_until_a_valid_address_is_entered() {
    let mut dialogs = Dialogs::default();
    dialogs.missing_url("<feed/>".into());
    send(&mut dialogs, Msg::Input("file:///tmp/rss".into()));
    assert!(send(&mut dialogs, Msg::Submit).is_empty());
    send(
        &mut dialogs,
        Msg::Input("  reader.example/feed?v=2#top  ".into()),
    );
    let effects = send(&mut dialogs, Msg::Submit);
    assert!(
        matches!(effects.as_slice(), [Effect::Storage(Storage::ImportFeedDocument { url, document })]
        if url == "https://reader.example/feed?v=2" && document == "<feed/>")
    );
    assert!(!dialogs.is_open());
}

#[test]
fn late_discovery_results_preserve_in_progress_edits() {
    let mut dialogs = Dialogs::default();
    send(&mut dialogs, Msg::NewFolder);
    send(&mut dialogs, Msg::Input("  Weekend reads  ".into()));
    dialogs.candidates(vec![
        ("https://reader.example/brief".into(), Some("Brief".into())),
        ("https://reader.example/full".into(), None),
    ]);
    let effects = send(&mut dialogs, Msg::Submit);
    assert!(
        matches!(effects.as_slice(), [Effect::Storage(Storage::CreateFolder(name))] if name == "Weekend reads")
    );
    send(&mut dialogs, Msg::ChooseCandidate(1));
    let effects = send(&mut dialogs, Msg::Submit);
    assert!(
        matches!(effects.as_slice(), [Effect::Network(Network::AddFeed(url))] if url.ends_with("/full"))
    );
    assert!(!dialogs.is_open());
}

#[test]
fn directory_keeps_checked_feeds_when_filter_changes() {
    let mut dialogs = Dialogs::default();
    send(&mut dialogs, Msg::Discover);
    assert!(send(&mut dialogs, Msg::Submit).is_empty());
    send(&mut dialogs, Msg::PickFeed(0));
    send(&mut dialogs, Msg::Input("linux".into()));
    let effects = send(&mut dialogs, Msg::Submit);
    assert!(
        matches!(effects.as_slice(), [Effect::Network(Network::AddDiscoveredFeeds(entries))]
        if entries.len() == 1 && entries[0].1 == ENTRIES[0].feed_url)
    );
}

#[test]
fn bulk_changes_require_confirmation_and_respect_scope() {
    let mut dialogs = Dialogs::default();
    assert!(send(&mut dialogs, Msg::UnstarAll).is_empty());
    assert!(send(&mut dialogs, Msg::Close).is_empty());
    assert!(send(&mut dialogs, Msg::Submit).is_empty());
    let scope = OwnedScope::Folder(3);
    assert!(send(&mut dialogs, Msg::MarkRead(scope.clone())).is_empty());
    let effects = send(&mut dialogs, Msg::Submit);
    assert!(
        matches!(effects.as_slice(), [Effect::Storage(Storage::MarkAllRead(value))] if value == &scope)
    );
}

#[test]
fn generated_key_is_redacted_and_requires_acknowledgment() {
    let mut dialogs = Dialogs::default();
    let secret = "nsec1example";
    let event = Msg::KeyInput(Zeroizing::new(secret.to_owned()));
    assert!(!format!("{event:?}").contains(secret));
    send(&mut dialogs, Msg::Nostr);
    dialogs.nostr(NostrEvent::Status(None));
    send(&mut dialogs, Msg::Generate);
    dialogs.nostr(NostrEvent::Generated {
        nsec: secret.into(),
        identity: feedlizard_nostr_backup::KeyIdentity {
            public_key_hex: String::new(),
            npub: "npub1example".into(),
        },
    });
    assert!(send(&mut dialogs, Msg::Submit).is_empty());
    send(&mut dialogs, Msg::Saved(true));
    let effects = send(&mut dialogs, Msg::Submit);
    assert!(
        matches!(effects.as_slice(), [Effect::Nostr(Nostr::StoreGenerated(value))] if value == secret)
    );
}

#[test]
fn preferences_clamp_and_round_zoom_and_ignore_invalid_intervals() {
    let mut dialogs = Dialogs::default();
    send(
        &mut dialogs,
        Msg::Settings {
            text_size: 100,
            style: Default::default(),
            appearance: 0,
            refresh_minutes: 0,
        },
    );
    for (input, expected) in [(0, 80), (106, 105), (108, 110), (u16::MAX, 160)] {
        let effects = send(&mut dialogs, Msg::TextSize(input));
        assert!(matches!(effects.as_slice(), [Effect::TextSize(size)] if *size == expected));
    }
    assert!(send(&mut dialogs, Msg::Interval(usize::MAX)).is_empty());
    assert!(matches!(
        send(&mut dialogs, Msg::Interval(2)).as_slice(),
        [Effect::RefreshMinutes(30)]
    ));
}

#[test]
fn invalid_private_key_keeps_the_editor_open_without_contacting_the_keyring() {
    let mut dialogs = Dialogs::default();
    send(&mut dialogs, Msg::Nostr);
    dialogs.nostr(NostrEvent::Status(None));
    send(&mut dialogs, Msg::Existing);
    send(
        &mut dialogs,
        Msg::KeyInput(Zeroizing::new("nsec1bad".into())),
    );
    assert!(send(&mut dialogs, Msg::Submit).is_empty());
    assert!(matches!(
        dialogs.screen,
        Some(Screen::Backup(nostr::Backup::Existing {
            invalid: true,
            ..
        }))
    ));
}

#[test]
fn nostr_restore_is_previewed_and_cancel_never_dispatches_a_merge() {
    let mut dialogs = Dialogs::default();
    send(&mut dialogs, Msg::Nostr);
    dialogs.nostr(NostrEvent::Status(Some(
        feedlizard_nostr_backup::KeyIdentity {
            public_key_hex: String::new(),
            npub: "npub1example".into(),
        },
    )));
    send(&mut dialogs, Msg::Restore);
    dialogs.nostr(NostrEvent::RestoreHistory(vec![SnapshotSummary {
        event_id: "first".into(),
        created_at: 100,
        subscriptions: 4,
        folders: 2,
    }]));
    assert!(send(&mut dialogs, Msg::Preview(1)).is_empty());
    let preview = send(&mut dialogs, Msg::Preview(0));
    assert!(
        matches!(preview.as_slice(), [Effect::Nostr(Nostr::PreviewRestore(id))] if id == "first")
    );
    dialogs.nostr(NostrEvent::RestorePreview {
        created_at: 100,
        subscriptions: 4,
        folders: 2,
        feeds_to_add: 3,
        feeds_already_present: 1,
    });
    assert!(send(&mut dialogs, Msg::Close).is_empty());
    assert!(send(&mut dialogs, Msg::Submit).is_empty());
}

#[test]
fn discover_submits_the_whole_directory_except_existing_subscriptions() {
    let mut dialogs = Dialogs::default();
    send(&mut dialogs, Msg::Discover);
    for index in 0..ENTRIES.len() {
        send(&mut dialogs, Msg::PickFeed(index));
    }
    // A subscription restored while the dialog is open uses a legacy alias.
    let mut library = feedlizard_storage::Library::open(":memory:").unwrap();
    library.import_opml(r#"<opml><body><outline text="NASA" xmlUrl="https://www.nasa.gov/feed/"/></body></opml>"#, 1).unwrap();
    let effects = dialogs.update(Msg::Submit, &library.list_feeds().unwrap(), &[]);
    let [Effect::Network(Network::AddDiscoveredFeeds(selected))] = effects.as_slice() else {
        panic!("expected a single batch of subscriptions");
    };
    let expected: Vec<_> = ENTRIES
        .iter()
        .filter(|e| e.id != "nasa")
        .map(|e| (e.name.to_owned(), e.feed_url.to_owned()))
        .collect();
    assert_eq!(selected, &expected);
}

#[test]
fn discover_goes_back_without_losing_other_topics() {
    let mut dialogs = Dialogs::default();
    send(&mut dialogs, Msg::Discover);
    let mut expected = Vec::new();
    for topic in ["Apple", "Books & History"] {
        let index = ENTRIES.iter().position(|e| e.category == topic).unwrap();
        send(&mut dialogs, Msg::Topic(Some(topic)));
        send(&mut dialogs, Msg::Input(ENTRIES[index].name.into()));
        send(&mut dialogs, Msg::PickFeed(index));
        expected.push((
            ENTRIES[index].name.to_owned(),
            ENTRIES[index].feed_url.to_owned(),
        ));
        let back = dialogs.escape();
        assert!(matches!(back, Msg::Topic(None)));
        send(&mut dialogs, back);
        assert!(matches!(dialogs.escape(), Msg::Close));
    }
    let effects = send(&mut dialogs, Msg::Submit);
    assert!(
        matches!(effects.as_slice(), [Effect::Network(Network::AddDiscoveredFeeds(feeds))] if feeds == &expected)
    );
}

#[test]
fn nostr_receipts_show_confirmed_and_total_relays() {
    for (successful, failed, summary) in [(5, 0, "5 of 5"), (3, 2, "3 of 5")] {
        let mut dialogs = Dialogs::default();
        let effects = dialogs.nostr(NostrEvent::BackupComplete { successful, failed });
        assert!(matches!(effects.as_slice(), [Effect::Toast(text)] if text.starts_with(summary)));
    }
}

#[test]
fn folder_editor_uses_the_database_character_limit() {
    let mut dialogs = Dialogs::default();
    send(&mut dialogs, Msg::NewFolder);
    send(&mut dialogs, Msg::Input("x".repeat(501)));
    assert!(send(&mut dialogs, Msg::Submit).is_empty());
    assert!(dialogs.is_open());
    let label = "新".repeat(500);
    send(&mut dialogs, Msg::Input(label.clone()));
    let effects = send(&mut dialogs, Msg::Submit);
    assert!(
        matches!(effects.as_slice(), [Effect::Storage(Storage::CreateFolder(name))] if name == &label)
    );
}

#[test]
fn temporary_filters_are_distinct_from_saving_and_deleting() {
    let mut dialogs = Dialogs::default();
    dialogs.open_filters(Box::default(), &[], &[], &[]);
    assert!(send(&mut dialogs, Msg::Submit).is_empty());
    send(&mut dialogs, Msg::Rule(Rule::Unread(true)));
    send(&mut dialogs, Msg::Rule(Rule::Period(2)));
    let effects = send(&mut dialogs, Msg::Submit);
    let [Effect::Filter(folder)] = effects.as_slice() else {
        panic!()
    };
    assert!(folder.id.is_none() && folder.filter.unread && folder.filter.days == 7);
    dialogs.open_filters(folder.clone(), &[], &[], &[]);
    send(&mut dialogs, Msg::Rule(Rule::Name("  This week  ".into())));
    let effects = send(&mut dialogs, Msg::Submit);
    let [Effect::Storage(Storage::SaveSmart(saved))] = effects.as_slice() else {
        panic!()
    };
    assert_eq!(saved.name, "This week");
    let mut entry = saved.clone();
    entry.id = Some(6);
    dialogs.open_filters(folder.clone(), &[], &[], &[*entry.clone()]);
    send(&mut dialogs, Msg::Rule(Rule::Name("THIS WEEK".into())));
    assert!(send(&mut dialogs, Msg::Submit).is_empty());
    assert!(dialogs.is_open());
    send(&mut dialogs, Msg::Close);
    dialogs.open_filters(entry, &[], &[], &[]);
    assert!(send(&mut dialogs, Msg::Rule(Rule::Delete)).is_empty());
    assert!(matches!(
        send(&mut dialogs, Msg::Submit).as_slice(),
        [Effect::Storage(Storage::DeleteSmart(6))]
    ));
}

#[test]
fn browser_requests_keep_edits_and_require_explicit_confirmation() {
    let mut d = Dialogs::default();
    send(&mut d, Msg::Add);
    send(&mut d, Msg::Input("unfinished".into()));
    let link = "https://example.org/rss?a=1&b=2";
    d.review_feed(link.into());
    d.review_feed(link.into());
    assert!(matches!(d.screen,Some(Screen::Add{ref url,..}) if url=="unfinished"));
    assert!(send(&mut d, Msg::Close).is_empty());
    assert!(matches!(d.screen,Some(Screen::Add{review:true,ref url,..}) if url==link));
    assert!(
        matches!(send(&mut d,Msg::Submit).as_slice(),[Effect::Network(Network::AddFeed(url))] if url==link)
    );
    assert!(!d.is_open());
    d.review_feed(link.into());
    assert!(send(&mut d, Msg::Close).is_empty());
    assert!(!d.is_open());
}

#[test]
fn queued_review_keeps_the_input_widget_in_sync_with_the_form() {
    use cosmic::iced::advanced::widget::{Tree, tree::NAMED};

    fn same_shape(actual: &Tree, fresh: &Tree) {
        assert_eq!(actual.tag, fresh.tag);
        assert_eq!(actual.children.len(), fresh.children.len());
        for (old, new) in actual.children.iter().zip(&fresh.children) {
            same_shape(old, new);
        }
    }

    for editor in [Msg::Add, Msg::NewFolder] {
        let mut d = Dialogs::default();
        send(&mut d, editor);
        send(&mut d, Msg::Input("draft".into()));
        let mut tree = Tree::new(d.view(&[]).unwrap().as_widget());
        d.review_feed("https://example.org/rss".into());
        for msg in [
            Msg::Close,
            Msg::Input(String::new()),
            Msg::Input("example.org".into()),
        ] {
            send(&mut d, msg);
            let mut dialog = d.view(&[]).unwrap();
            // Reconcile the existing controls as iced does before laying out a frame.
            NAMED.with(|named| *named.borrow_mut() = tree.take_all_named());
            tree.diff(dialog.as_widget_mut());
            NAMED.with(|named| named.borrow_mut().clear());
            same_shape(&tree, &Tree::new(dialog.as_widget()));
        }
    }
}

#[test]
fn firefox_checks_only_on_install_and_can_retry() {
    let mut d = Dialogs::default();
    assert!(send(&mut d, Msg::Firefox).is_empty());
    assert!(matches!(
        send(&mut d, Msg::InstallFirefox).as_slice(),
        [Effect::Task(_)]
    ));
    assert!(send(&mut d, Msg::FirefoxChecked(1, Err("Offline"))).is_empty());
    assert!(matches!(
        send(&mut d, Msg::InstallFirefox).as_slice(),
        [Effect::Task(_)]
    ));
    let link = "https://github.com/fagioli/FeedLizard-COSMIC/releases/download/firefox/feedlizard-0.1.0.xpi";
    assert!(
        matches!(send(&mut d,Msg::FirefoxChecked(2,Ok(link.into()))).as_slice(),
        [Effect::OpenExtension(url)] if url==link)
    );
    assert!(matches!(
        send(&mut d, Msg::CopyFirefoxUrl).as_slice(),
        [Effect::Task(_), Effect::Toast(_)]
    ));
    send(&mut d, Msg::Close);
    assert!(!d.is_open());
}

#[test]
fn skipping_firefox_ignores_a_late_download_check() {
    let mut d = Dialogs::default();
    assert!(send(&mut d, Msg::Firefox).is_empty());
    assert!(matches!(
        send(&mut d, Msg::InstallFirefox).as_slice(),
        [Effect::Task(_)]
    ));
    assert!(send(&mut d, Msg::InstallFirefox).is_empty());
    assert!(send(&mut d, Msg::Close).is_empty());
    send(&mut d, Msg::Firefox);
    assert!(send(&mut d, Msg::FirefoxChecked(1, Ok("old".into()))).is_empty());
    assert!(matches!(
        d.screen,
        Some(Screen::Firefox(firefox::Setup::Ready))
    ));
}

#[test]
fn existing_subscription_opens_locally_but_edited_address_and_import_are_not_discarded() {
    let mut library = feedlizard_storage::Library::open(":memory:").unwrap();
    library.import_opml(r#"<opml><body><outline text="Daily" xmlUrl="https://example.org/news?topic=1"/></body></opml>"#, 1).unwrap();
    let feeds = library.list_feeds().unwrap();
    let mut d = Dialogs::default();
    let address = "https://EXAMPLE.org:443/news?topic=1#top";
    d.review_feed(address.into());
    let opened = d.update(Msg::Submit, &feeds, &[]);
    assert!(matches!(opened.as_slice(), [Effect::OpenFeed(id)] if id == &feeds[0].stable_id));
    d.review_feed(address.into());
    send(
        &mut d,
        Msg::Input("https://example.org/news?topic=2".into()),
    );
    assert!(
        matches!(d.update(Msg::Submit, &feeds, &[]).as_slice(), [Effect::Network(Network::AddFeed(url))] if url.ends_with("topic=2"))
    );
    d.candidates(vec![(address.into(), None)]);
    assert!(matches!(
        d.update(Msg::Submit, &feeds, &[]).as_slice(),
        [Effect::OpenFeed(_)]
    ));
    d.missing_url("<feed/>".into());
    send(&mut d, Msg::Input(address.into()));
    assert!(matches!(
        d.update(Msg::Submit, &feeds, &[]).as_slice(),
        [Effect::Storage(Storage::ImportFeedDocument { .. })]
    ));
}
