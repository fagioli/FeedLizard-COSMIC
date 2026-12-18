// SPDX-License-Identifier: MPL-2.0
use super::*;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ArticleFilter {
    pub terms: String,
    pub feed_id: Option<String>,
    pub folder_id: Option<String>,
    pub days: u8,
    pub unread: bool,
    pub starred: bool,
    pub later: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SmartFolder {
    pub id: Option<i64>,
    pub name: String,
    pub filter: ArticleFilter,
}

impl ArticleFilter {
    pub fn valid(&self) -> bool {
        let terms = self.terms.trim();
        matches!(self.days, 0 | 1 | 7 | 30)
            && !(self.feed_id.is_some() && self.folder_id.is_some())
            && !terms.contains('\0')
            && terms.chars().count() <= 256
            && terms.split_whitespace().count() <= 20
            && (!terms.is_empty()
                || self.unread
                || self.starred
                || self.later
                || self.days > 0
                || self.feed_id.is_some()
                || self.folder_id.is_some())
    }

    pub(super) fn selection(&self, values: &mut Vec<Value>) -> Result<String, StorageError> {
        let mut sql = String::from(
            "SELECT a.rowid FROM articles a JOIN feeds f ON f.stable_id=a.feed_stable_id WHERE 1=1",
        );
        self.conditions(&mut sql, values)?;
        Ok(sql)
    }

    pub(super) fn conditions(
        &self,
        sql: &mut String,
        values: &mut Vec<Value>,
    ) -> Result<(), StorageError> {
        if !self.valid() {
            return Err(StorageError::InvalidInput("article filter"));
        }
        if let Some(query) = safe_fts_query(&self.terms) {
            sql.push_str(
                " AND a.rowid IN (SELECT rowid FROM article_fts WHERE article_fts MATCH ?)",
            );
            values.push(query.into());
        }
        if let Some(id) = &self.feed_id {
            sql.push_str(" AND a.feed_stable_id=?");
            values.push(id.clone().into());
        }
        if let Some(id) = &self.folder_id {
            sql.push_str(" AND f.folder_id=(SELECT id FROM folders WHERE stable_id=?)");
            values.push(id.clone().into());
        }
        if self.days > 0 {
            let now = jiff::ZonedDateTime::now();
            let bounds = || -> Result<_, jiff::Error> {
                let start = now
                    .checked_sub(jiff::Span::new().days(i64::from(self.days) - 1))?
                    .start_of_day()?;
                let end = now.tomorrow()?.start_of_day()?;
                Ok([start.timestamp().as_second(), end.timestamp().as_second()])
            };
            sql.push_str(" AND COALESCE(a.published_at,a.updated_at,a.inserted_at)>=? AND COALESCE(a.published_at,a.updated_at,a.inserted_at)<?");
            values.extend(
                bounds()
                    .map_err(|_| StorageError::InvalidInput("date range"))?
                    .map(Value::Integer),
            );
        }
        if self.unread {
            sql.push_str(" AND a.is_read=0");
        }
        if self.starred {
            sql.push_str(" AND a.is_starred=1");
        }
        if self.later {
            sql.push_str(" AND a.stable_id IN (SELECT article_id FROM read_later)");
        }
        Ok(())
    }
}

impl Library {
    pub fn smart_folders(&self) -> Result<Vec<SmartFolder>, StorageError> {
        let mut statement = self
            .connection
            .prepare(
                "SELECT id,name,terms,feed_id,folder_id,days,unread,starred,later
             FROM smart_folders ORDER BY name COLLATE NOCASE,id",
            )
            .map_err(sqlite)?;
        statement
            .query_map([], |row| {
                Ok(SmartFolder {
                    id: Some(row.get(0)?),
                    name: row.get(1)?,
                    filter: ArticleFilter {
                        terms: row.get(2)?,
                        feed_id: row.get(3)?,
                        folder_id: row.get(4)?,
                        days: row.get(5)?,
                        unread: row.get(6)?,
                        starred: row.get(7)?,
                        later: row.get(8)?,
                    },
                })
            })
            .map_err(sqlite)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(sqlite)
    }

    pub fn save_smart_folder(&self, folder: &SmartFolder) -> Result<i64, StorageError> {
        let name = folder.name.trim();
        if name.is_empty()
            || name.chars().count() > 80
            || name.contains('\0')
            || !folder.filter.valid()
        {
            return Err(StorageError::InvalidInput("smart folder"));
        }
        let f = &folder.filter;
        let sql = if folder.id.is_some() {
            "UPDATE smart_folders SET name=?2,terms=?3,feed_id=?4,folder_id=?5,days=?6,unread=?7,starred=?8,later=?9 WHERE id=?1 RETURNING id"
        } else {
            "INSERT INTO smart_folders(id,name,terms,feed_id,folder_id,days,unread,starred,later) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9) RETURNING id"
        };
        self.connection
            .query_row(
                sql,
                params![
                    folder.id,
                    name,
                    f.terms.trim(),
                    f.feed_id,
                    f.folder_id,
                    f.days,
                    f.unread,
                    f.starred,
                    f.later
                ],
                |row| row.get(0),
            )
            .optional()
            .map_err(sqlite)?
            .ok_or(StorageError::NotFound("smart folder"))
    }

    pub fn delete_smart_folder(&self, id: i64) -> Result<(), StorageError> {
        if self
            .connection
            .execute("DELETE FROM smart_folders WHERE id=?", [id])
            .map_err(sqlite)?
            == 0
        {
            return Err(StorageError::NotFound("smart folder"));
        }
        Ok(())
    }
}
