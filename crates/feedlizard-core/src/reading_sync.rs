//! Version 1 cross-device reading state. Clocks are Unix milliseconds.
//! Zero means untouched. Anchors and the choice of scroll vs pages stay local.
use serde::{Deserialize, Serialize};
pub const MAX_ITEMS: usize = 160;
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub id: String,
    pub read: bool,
    pub read_at: i64,
    pub star: bool,
    pub star_at: i64,
    pub full: bool,
    pub progress: f32,
    pub position_at: i64,
}
impl State {
    pub fn valid(&self, now_ms: i64) -> bool {
        let Some(hash) = self.id.strip_prefix("article:v1:") else {
            return false;
        };
        hash.len() == 64
            && hash
                .bytes()
                .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase())
            && [self.read_at, self.star_at, self.position_at]
                .into_iter()
                .all(|v| (0..=now_ms.saturating_add(300_000)).contains(&v))
            && (!self.read || self.read_at > 0)
            && (!self.star || self.star_at > 0)
            && (0.0..=1.).contains(&self.progress)
            && (self.position_at > 0 || (self.progress == 0. && !self.full))
    }
    pub fn merge(&mut self, other: &Self) {
        if self.id != other.id {
            return;
        }
        if (other.read_at, other.read) > (self.read_at, self.read) {
            self.read_at = other.read_at;
            self.read = other.read;
        }
        if (other.star_at, other.star) > (self.star_at, self.star) {
            self.star_at = other.star_at;
            self.star = other.star;
        }
        if (other.position_at, other.progress, other.full)
            > (self.position_at, self.progress, self.full)
        {
            self.position_at = other.position_at;
            self.progress = other.progress;
            self.full = other.full;
        }
    }
}
