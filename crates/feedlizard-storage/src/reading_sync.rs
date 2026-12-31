use super::*;
use feedlizard_core::reading_sync::{MAX_ITEMS, State};

const SELECT:&str="SELECT a.stable_id,a.is_read,a.read_ms,a.is_starred,a.star_ms,
 COALESCE(p.full_text,0),COALESCE(p.progress,0),COALESCE(p.position_ms,0)
 FROM articles a LEFT JOIN reading_positions p ON p.article_id=a.stable_id
 AND p.full_text=(SELECT full_text FROM reading_positions WHERE article_id=a.stable_id ORDER BY reading_order DESC,full_text DESC LIMIT 1)";
fn state(r: &Row<'_>) -> rusqlite::Result<State> {
    Ok(State {
        id: r.get(0)?,
        read: r.get(1)?,
        read_at: r.get(2)?,
        star: r.get(3)?,
        star_at: r.get(4)?,
        full: r.get(5)?,
        progress: r.get(6)?,
        position_at: r.get(7)?,
    })
}
impl Library {
    pub fn recent_changes(&self) -> Result<Vec<State>, StorageError> {
        self.connection
            .prepare(&format!(
                "{SELECT} WHERE a.read_ms>0 OR a.star_ms>0 OR p.position_ms>0
        ORDER BY max(a.read_ms,a.star_ms,coalesce(p.position_ms,0)) DESC,a.stable_id LIMIT ?1"
            ))
            .map_err(sqlite)?
            .query_map([MAX_ITEMS as i64], state)
            .map_err(sqlite)?
            .collect::<Result<_, _>>()
            .map_err(sqlite)
    }
    pub fn apply_changes(&mut self, remote: &[State], now: i64) -> Result<usize, StorageError> {
        if remote.iter().any(|s| !s.valid(now.saturating_mul(1000))) {
            return Err(StorageError::InvalidInput("invalid reading state"));
        }
        let tx = self
            .connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(sqlite)?;
        let mut count = 0;
        let mut sorted: Vec<_> = remote.iter().collect();
        sorted.sort_by_key(|s| s.position_at);
        {
            let mut find = tx
                .prepare(&format!("{SELECT} WHERE a.stable_id=?1"))
                .map_err(sqlite)?;
            for change in sorted {
                let Some(local) = find
                    .query_row([&change.id], state)
                    .optional()
                    .map_err(sqlite)?
                else {
                    continue;
                };
                let mut next = local.clone();
                next.merge(change);
                if next == local {
                    continue;
                }
                if (next.read_at, next.star_at, next.read, next.star)
                    != (local.read_at, local.star_at, local.read, local.star)
                {
                    tx.execute("UPDATE articles SET is_read=?2,read_ms=?3,is_starred=?4,star_ms=?5,modified_at=?6 WHERE stable_id=?1",
                        params![next.id,next.read,next.read_at,next.star,next.star_at,now]).map_err(sqlite)?;
                }
                if (next.position_at, next.progress, next.full)
                    != (local.position_at, local.progress, local.full)
                {
                    tx.execute("INSERT INTO reading_positions(article_id,progress,full_text,paged,reading_order,position_ms)
                    VALUES (?1,?2,?3,0,(SELECT COALESCE(MAX(reading_order),0)+1 FROM reading_positions),?4)
                    ON CONFLICT(article_id,full_text) DO UPDATE SET progress=excluded.progress,anchor=NULL,
                    reading_order=excluded.reading_order,position_ms=excluded.position_ms",params![next.id,next.progress,next.full,next.position_at]).map_err(sqlite)?;
                }
                count += 1;
            }
        }
        tx.commit().map_err(sqlite)?;
        Ok(count)
    }
}
