use super::*;
use feedlizard_core::reading_sync::{MAX_ITEMS, State};

const ID: &str = "feedlizard-reading-v1";

fn validate(items: &[State], timestamp: i64) -> Result<(), BackupError> {
    if timestamp < 0
        || items.len() > MAX_ITEMS
        || items.is_empty()
        || items
            .iter()
            .any(|s| !s.valid(timestamp.saturating_mul(1000)))
    {
        return Err(BackupError::InvalidBackup("invalid reading states".into()));
    }
    Ok(())
}

pub fn create_reading_event(
    nsec: &str,
    states: &[State],
    created: i64,
) -> Result<Event, BackupError> {
    validate(states, created)?;
    let raw = serde_json::to_string(states)
        .map_err(|_| BackupError::InvalidBackup("invalid reading states".into()))?;
    if raw.len() > MAX_ENVELOPE_BYTES {
        return Err(BackupError::SizeLimit);
    }
    seal(&parse_keys(nsec)?, raw, created, ID)
}

fn open(keys: &Keys, event: &Event, now: i64) -> Result<Vec<State>, BackupError> {
    verify_event(keys, event, ID)?;
    let stamp = i64::try_from(event.created_at.as_secs())
        .map_err(|_| BackupError::InvalidBackup("invalid time".into()))?;
    if stamp > now.saturating_add(300) {
        return Err(BackupError::InvalidBackup("future event".into()));
    }
    let raw = nip44::decrypt(keys.secret_key(), &keys.public_key(), &event.content)
        .map_err(|_| BackupError::InvalidBackup("decryption failed".into()))?;
    if raw.len() > MAX_ENVELOPE_BYTES {
        return Err(BackupError::SizeLimit);
    }
    let items: Vec<State> = serde_json::from_str(&raw)
        .map_err(|_| BackupError::InvalidBackup("invalid reading state".into()))?;
    validate(&items, stamp.min(now))?;
    Ok(items)
}

impl RelayClient {
    pub async fn fetch_reading(
        &self,
        nsec: &str,
        now: i64,
    ) -> Result<(Vec<State>, bool), BackupError> {
        let keys = parse_keys(nsec)?;
        let (mut events, partial) = self.fetch_events(nsec, ID).await?;
        events.sort_by_key(|e| std::cmp::Reverse(e.event.created_at));
        let mut valid = HashSet::new();
        let mut merged = HashMap::<String, State>::new();
        for RelayEvent { event, .. } in events {
            if valid.contains(&event.id) {
                continue;
            }
            let Ok(states) = open(&keys, &event, now) else {
                continue;
            };
            valid.insert(event.id);
            for state in states {
                merged
                    .entry(state.id.clone())
                    .and_modify(|item| item.merge(&state))
                    .or_insert(state);
            }
            if valid.len() == MAX_HISTORY_CANDIDATES {
                break;
            }
        }
        Ok((merged.into_values().collect(), partial))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encrypted_state_is_scoped_signed_and_bounded() {
        let secret = generate_key().unwrap().nsec;
        let keys = parse_keys(&secret).unwrap();
        let item = State {
            id: format!("article:v1:{}", "a".repeat(64)),
            read: true,
            star: false,
            read_at: 1000,
            star_at: 2000,
            progress: 0.375,
            position_at: 3000,
            full: true,
        };
        let batch = vec![item.clone(); MAX_ITEMS];
        let mut event = create_reading_event(&secret, &batch, 4).unwrap();
        assert!(!event.content.contains("article:v1:"));
        assert_eq!(open(&keys, &event, 4).unwrap(), batch);
        assert!(decrypt_backup_event(&secret, &event).is_err());
        assert!(open(&Keys::generate(), &event, 4).is_err());
        assert!(create_reading_event(&secret, &vec![item.clone(); MAX_ITEMS + 1], 4).is_err());
        assert!(
            create_reading_event(
                &secret,
                &[State {
                    progress: 1.5,
                    ..item
                }],
                4
            )
            .is_err()
        );
        event.content.push('x');
        assert!(open(&keys, &event, 4).is_err());
    }
}
