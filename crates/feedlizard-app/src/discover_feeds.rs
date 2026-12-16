//! Browsing and searching the bundled directory never contacts publishers.
use feedlizard_core::identity::feed_id;
use feedlizard_storage::FeedRecord;
use std::{collections::HashSet, sync::LazyLock};

pub struct Entry {
    pub id: &'static str,
    pub name: &'static str,
    pub feed_url: &'static str,
    pub website_url: &'static str,
    pub category: &'static str,
    aliases: &'static [&'static str],
}

const fn entry(
    id: &'static str,
    name: &'static str,
    feed_url: &'static str,
    website_url: &'static str,
    category: &'static str,
    aliases: &'static [&'static str],
) -> Entry {
    Entry {
        id,
        name,
        feed_url,
        website_url,
        category,
        aliases,
    }
}

include!("discover_catalog.rs");

// Keep selections tied to the original directory index across searches.
static SEARCH: LazyLock<Vec<String>> = LazyLock::new(|| {
    ENTRIES
        .iter()
        .map(|item| {
            format!(
                "{} {} {} {} {}",
                item.id, item.name, item.category, item.website_url, item.feed_url
            )
            .to_lowercase()
        })
        .collect()
});

pub fn matches(query: &str) -> impl Iterator<Item = (usize, &'static Entry)> {
    let terms: Vec<_> = query.split_whitespace().map(str::to_lowercase).collect();
    ENTRIES
        .iter()
        .enumerate()
        .filter(move |(index, _)| terms.iter().all(|term| SEARCH[*index].contains(term)))
}

static SUBSCRIPTION_KEYS: LazyLock<Vec<Vec<String>>> = LazyLock::new(|| {
    ENTRIES
        .iter()
        .map(|item| {
            std::iter::once(item.feed_url)
                .chain(item.aliases.iter().copied())
                .map(feed_id)
                .collect()
        })
        .collect()
});

pub fn subscriptions(feeds: &[FeedRecord]) -> Vec<bool> {
    let ids: HashSet<_> = feeds.iter().map(|feed| feed.stable_id.as_str()).collect();
    SUBSCRIPTION_KEYS
        .iter()
        .map(|keys| keys.iter().any(|key| ids.contains(key.as_str())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_ios_feed_has_one_identity_and_a_searchable_category() {
        let mut ids = HashSet::new();
        let mut urls = std::collections::HashMap::new();
        let mut categories = HashSet::new();
        assert_eq!(ENTRIES.len(), 324);
        for (i, item) in ENTRIES.iter().enumerate() {
            assert!(ids.insert(item.id));
            if i == 0 || ENTRIES[i - 1].category != item.category {
                assert!(
                    categories.insert(item.category),
                    "split category {}",
                    item.category
                );
            }
            for raw in [item.website_url, item.feed_url]
                .into_iter()
                .chain(item.aliases.iter().copied())
            {
                let url = url::Url::parse(raw).unwrap();
                assert!(url.scheme() == "https" && url.host().is_some(), "{raw}");
            }
            for key in &SUBSCRIPTION_KEYS[i] {
                assert_eq!(*urls.entry(key).or_insert(item.id), item.id);
            }
            assert!(matches(&format!("{} {}", item.category, item.name)).any(|(j, _)| i == j));
        }
        assert_eq!(categories.len(), 21);
        assert_eq!(matches("").count(), ENTRIES.len());
        assert!(matches("  linux  FEDORA ").any(|(_, item)| item.id == "fedora-magazine"));
    }

    #[test]
    fn beta_science_subscriptions_still_count_as_following() {
        for (id, url) in [
            ("nasa", "https://www.nasa.gov/feed/"),
            ("science-daily", "https://www.sciencedaily.com/rss/all.xml"),
        ] {
            let i = ENTRIES.iter().position(|item| item.id == id).unwrap();
            assert!(SUBSCRIPTION_KEYS[i].contains(&feed_id(url)));
        }
    }
}
