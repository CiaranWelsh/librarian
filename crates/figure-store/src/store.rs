use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use sha2::{Digest, Sha256};

use crate::media_type::MediaType;

const STORE_FILE_NAME: &str = "figures.sqlite";

/// Ends the caption in a figure's searchable text. Captions never hold it, because marker's
/// caption text is whitespace-collapsed.
const CAPTION_END: &str = "\n\n";

const SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS figure (
    resource    TEXT    NOT NULL,
    number      INTEGER NOT NULL,
    page        INTEGER NOT NULL,
    caption     TEXT    NOT NULL,
    description TEXT,
    media_type  TEXT    NOT NULL,
    image       BLOB    NOT NULL,
    PRIMARY KEY (resource, number)
) STRICT;";

/// One collection's figures, keyed by the work's resource slug and the figure's number.
/// Numbers run 1, 2, 3 in reading order within a work because `replace_work` assigns them.
pub struct FigureStore {
    connection: Connection,
}

/// A figure as extracted from its PDF, before the store numbers it. `page` counts from 1.
#[derive(Debug, Clone, PartialEq)]
pub struct FigureDraft {
    pub page: u32,
    pub caption: String,
    pub media_type: MediaType,
    pub image: Vec<u8>,
}

/// A stored figure's text, without its image.
#[derive(Debug, Clone, PartialEq)]
pub struct FigureText {
    pub number: u32,
    pub page: u32,
    pub caption: String,
    pub description: Option<String>,
}

impl FigureText {
    /// The text a figure is found by: its caption, then a blank line and its description.
    pub fn searchable_text(&self) -> String {
        match &self.description {
            Some(description) => format!("{}{CAPTION_END}{description}", self.caption),
            None => self.caption.clone(),
        }
    }
}

/// The caption at the head of a figure's searchable text.
pub fn caption_in(searchable_text: &str) -> &str {
    searchable_text
        .split(CAPTION_END)
        .next()
        .unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq)]
pub struct FigureImage {
    pub media_type: MediaType,
    pub bytes: Vec<u8>,
}

/// One work's figures taken together. `content_hash` changes whenever any of them changes.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkFigures {
    pub resource: String,
    pub content_hash: String,
    pub undescribed_figures: u32,
}

impl WorkFigures {
    pub fn is_fully_described(&self) -> bool {
        self.undescribed_figures == 0
    }
}

#[derive(Debug, thiserror::Error)]
pub enum FigureStoreError {
    #[error("figure store: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("figure store holds an unknown media type: {0}")]
    UnknownMediaType(String),
}

impl FigureStore {
    /// Where a collection's figure store lives in the corpus.
    pub fn path_in(corpus_root: &Path, collection: &str) -> PathBuf {
        corpus_root.join(collection).join(STORE_FILE_NAME)
    }

    /// Opens the store for writing, creating it when missing.
    pub fn open(path: &Path) -> Result<Self, FigureStoreError> {
        let connection = Connection::open(path)?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.execute_batch(SCHEMA_SQL)?;
        Ok(Self { connection })
    }

    /// Opens an existing store for reading, failing rather than creating one.
    pub fn open_read_only(path: &Path) -> Result<Self, FigureStoreError> {
        let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        Ok(Self { connection })
    }

    /// Replaces all of a work's figures with `figures`, numbered from 1 in the order given.
    pub fn replace_work(
        &mut self,
        resource: &str,
        figures: &[FigureDraft],
    ) -> Result<(), FigureStoreError> {
        let transaction = self.connection.transaction()?;
        transaction.execute("DELETE FROM figure WHERE resource = ?1", [resource])?;
        {
            let mut insert = transaction.prepare(
                "INSERT INTO figure (resource, number, page, caption, media_type, image)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for (number, figure) in (1u32..).zip(figures) {
                insert.execute(params![
                    resource,
                    number,
                    figure.page,
                    figure.caption,
                    figure.media_type.as_mime(),
                    figure.image,
                ])?;
            }
        }
        transaction.commit()?;
        Ok(())
    }

    /// The figures that have no description yet, as `(resource, figure)`, by work and with each
    /// work's last figure first, so removing one never renumbers a figure still to come.
    pub fn undescribed(&self) -> Result<Vec<(String, FigureText)>, FigureStoreError> {
        let mut statement = self.connection.prepare(
            "SELECT resource, number, page, caption FROM figure
             WHERE description IS NULL ORDER BY resource, number DESC",
        )?;
        let figures = statement
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    FigureText {
                        number: row.get(1)?,
                        page: row.get(2)?,
                        caption: row.get(3)?,
                        description: None,
                    },
                ))
            })?
            .collect::<Result<_, _>>()?;
        Ok(figures)
    }

    pub fn set_description(
        &mut self,
        resource: &str,
        number: u32,
        description: &str,
    ) -> Result<(), FigureStoreError> {
        self.connection.execute(
            "UPDATE figure SET description = ?3 WHERE resource = ?1 AND number = ?2",
            params![resource, number, description],
        )?;
        Ok(())
    }

    /// Removes one figure and moves the work's later figures down a number, so a work's
    /// numbers stay 1, 2, 3 without gaps.
    pub fn remove_figure(&mut self, resource: &str, number: u32) -> Result<(), FigureStoreError> {
        let transaction = self.connection.transaction()?;
        transaction.execute(
            "DELETE FROM figure WHERE resource = ?1 AND number = ?2",
            params![resource, number],
        )?;
        // Through negative numbers, because SQLite checks the key row by row and a direct
        // `number - 1` could meet a row not yet moved.
        transaction.execute(
            "UPDATE figure SET number = -(number - 1) WHERE resource = ?1 AND number > ?2",
            params![resource, number],
        )?;
        transaction.execute(
            "UPDATE figure SET number = -number WHERE resource = ?1 AND number < 0",
            [resource],
        )?;
        transaction.commit()?;
        Ok(())
    }

    pub fn has_work(&self, resource: &str) -> Result<bool, FigureStoreError> {
        Ok(self.connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM figure WHERE resource = ?1)",
            [resource],
            |row| row.get(0),
        )?)
    }

    pub fn works(&self) -> Result<Vec<WorkFigures>, FigureStoreError> {
        self.resources()?
            .into_iter()
            .map(|resource| {
                let content_hash = self.content_hash(&resource)?;
                let undescribed_figures = self.connection.query_row(
                    "SELECT count(*) FROM figure WHERE resource = ?1 AND description IS NULL",
                    [&resource],
                    |row| row.get(0),
                )?;
                Ok(WorkFigures {
                    resource,
                    content_hash,
                    undescribed_figures,
                })
            })
            .collect()
    }

    /// A work's figures in reading order.
    pub fn figures(&self, resource: &str) -> Result<Vec<FigureText>, FigureStoreError> {
        let mut statement = self.connection.prepare(
            "SELECT number, page, caption, description FROM figure
             WHERE resource = ?1 ORDER BY number",
        )?;
        let figures = statement
            .query_map([resource], |row| {
                Ok(FigureText {
                    number: row.get(0)?,
                    page: row.get(1)?,
                    caption: row.get(2)?,
                    description: row.get(3)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(figures)
    }

    pub fn image(
        &self,
        resource: &str,
        number: u32,
    ) -> Result<Option<FigureImage>, FigureStoreError> {
        let stored: Option<(String, Vec<u8>)> = self
            .connection
            .query_row(
                "SELECT media_type, image FROM figure WHERE resource = ?1 AND number = ?2",
                params![resource, number],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        stored
            .map(|(mime, bytes)| {
                let media_type =
                    MediaType::from_mime(&mime).ok_or(FigureStoreError::UnknownMediaType(mime))?;
                Ok(FigureImage { media_type, bytes })
            })
            .transpose()
    }

    fn resources(&self) -> Result<Vec<String>, FigureStoreError> {
        let mut statement = self
            .connection
            .prepare("SELECT DISTINCT resource FROM figure ORDER BY resource")?;
        let resources = statement
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(resources)
    }

    fn content_hash(&self, resource: &str) -> Result<String, FigureStoreError> {
        let mut statement = self.connection.prepare(
            "SELECT number, page, caption, description, media_type, image FROM figure
             WHERE resource = ?1 ORDER BY number",
        )?;
        let mut rows = statement.query([resource])?;
        let mut hasher = Sha256::new();
        while let Some(row) = rows.next()? {
            hasher.update(row.get::<_, u32>(0)?.to_le_bytes());
            hasher.update(row.get::<_, u32>(1)?.to_le_bytes());
            hash_field(&mut hasher, row.get::<_, String>(2)?.as_bytes());
            match row.get::<_, Option<String>>(3)? {
                Some(description) => {
                    hasher.update([1]);
                    hash_field(&mut hasher, description.as_bytes());
                }
                None => hasher.update([0]),
            }
            hash_field(&mut hasher, row.get::<_, String>(4)?.as_bytes());
            hash_field(&mut hasher, &row.get::<_, Vec<u8>>(5)?);
        }
        Ok(hex::encode(hasher.finalize()))
    }
}

/// Length-prefixed so that two different rows can never hash the same bytes.
fn hash_field(hasher: &mut Sha256, field: &[u8]) {
    hasher.update((field.len() as u64).to_le_bytes());
    hasher.update(field);
}

#[cfg(test)]
mod tests {
    use super::*;

    const JPEG: [u8; 4] = [0xFF, 0xD8, 0xFF, 0xE0];

    fn in_memory() -> FigureStore {
        FigureStore::open(Path::new(":memory:")).unwrap()
    }

    fn draft(page: u32, caption: &str) -> FigureDraft {
        FigureDraft {
            page,
            caption: caption.into(),
            media_type: MediaType::Jpeg,
            image: JPEG.to_vec(),
        }
    }

    #[test]
    fn a_work_s_figures_are_numbered_from_one_in_reading_order() {
        let mut store = in_memory();
        store
            .replace_work(
                "gqm",
                &[
                    draft(6, "Figure 1: Meta-model"),
                    draft(13, "Figure 2: Example"),
                ],
            )
            .unwrap();

        let numbers_and_pages: Vec<(u32, u32)> = store
            .figures("gqm")
            .unwrap()
            .iter()
            .map(|figure| (figure.number, figure.page))
            .collect();
        assert_eq!(numbers_and_pages, vec![(1, 6), (2, 13)]);
    }

    #[test]
    fn replacing_a_work_drops_its_old_figures_and_keeps_other_works() {
        let mut store = in_memory();
        store
            .replace_work("gqm", &[draft(6, "old"), draft(13, "old")])
            .unwrap();
        store
            .replace_work("ddd", &[draft(40, "context map")])
            .unwrap();

        store.replace_work("gqm", &[draft(7, "new")]).unwrap();

        assert_eq!(store.figures("gqm").unwrap().len(), 1);
        assert_eq!(store.figures("ddd").unwrap()[0].caption, "context map");
    }

    #[test]
    fn a_stored_image_comes_back_with_its_media_type() {
        let mut store = in_memory();
        store.replace_work("gqm", &[draft(6, "Figure 1")]).unwrap();

        let image = store.image("gqm", 1).unwrap().unwrap();

        assert_eq!(image.media_type, MediaType::Jpeg);
        assert_eq!(image.bytes, JPEG.to_vec());
        assert_eq!(store.image("gqm", 2).unwrap(), None);
    }

    #[test]
    fn changing_a_work_changes_its_content_hash_only() {
        let mut store = in_memory();
        store
            .replace_work("ddd", &[draft(40, "context map")])
            .unwrap();
        store.replace_work("gqm", &[draft(6, "Figure 1")]).unwrap();
        let before = store.works().unwrap();

        store
            .replace_work("gqm", &[draft(6, "Figure 1, corrected")])
            .unwrap();
        let after = store.works().unwrap();

        assert_eq!(before[0], after[0]);
        assert_eq!(before[1].resource, "gqm");
        assert_ne!(before[1].content_hash, after[1].content_hash);
    }

    #[test]
    fn a_described_figure_leaves_the_undescribed_list_and_changes_its_work_s_hash() {
        let mut store = in_memory();
        store
            .replace_work("gqm", &[draft(6, "Figure 1"), draft(13, "Figure 2")])
            .unwrap();
        let hash_before = store.works().unwrap()[0].content_hash.clone();

        store
            .set_description("gqm", 1, "Two panels joined by arrows.")
            .unwrap();

        let undescribed: Vec<u32> = store
            .undescribed()
            .unwrap()
            .iter()
            .map(|(_, figure)| figure.number)
            .collect();
        assert_eq!(undescribed, vec![2]);
        let work = &store.works().unwrap()[0];
        assert_ne!(work.content_hash, hash_before);
        assert_eq!(work.undescribed_figures, 1);
    }

    #[test]
    fn removing_a_figure_moves_the_later_ones_down_a_number() {
        let mut store = in_memory();
        store
            .replace_work(
                "hfdp",
                &[
                    draft(1, "cover"),
                    draft(84, "observer"),
                    draft(200, "principles"),
                ],
            )
            .unwrap();

        store.remove_figure("hfdp", 1).unwrap();

        let figures: Vec<(u32, String)> = store
            .figures("hfdp")
            .unwrap()
            .into_iter()
            .map(|figure| (figure.number, figure.caption))
            .collect();
        assert_eq!(
            figures,
            vec![(1, "observer".to_string()), (2, "principles".to_string())]
        );
    }

    #[test]
    fn the_caption_comes_back_out_of_a_figure_s_searchable_text() {
        for description in [None, Some("Two panels joined by arrows.".to_string())] {
            let figure = FigureText {
                number: 1,
                page: 6,
                caption: "Figure 1: Meta-model".into(),
                description,
            };
            assert_eq!(
                caption_in(&figure.searchable_text()),
                "Figure 1: Meta-model"
            );
        }
    }

    #[test]
    fn opening_a_missing_store_read_only_fails_without_creating_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = FigureStore::path_in(dir.path(), "software");
        std::fs::create_dir(dir.path().join("software")).unwrap();

        assert!(FigureStore::open_read_only(&path).is_err());
        assert!(!path.exists());
    }
}
