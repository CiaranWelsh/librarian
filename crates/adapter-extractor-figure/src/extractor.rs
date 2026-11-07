use figure_store::{FigureSource, FigureStore, FigureStoreError};
use librarian_domain::{
    AdapterIdentity, ConfigHash, Document, ExtractedText, Extractor, SpanKind, StageVersion,
    TextSpan,
};

/// Reads one work's figures out of its collection's figure store, one caption span per figure
/// in reading order, carrying the figure's page.
#[derive(Default)]
pub struct FigureExtractor;

impl FigureExtractor {
    pub fn new() -> Self {
        Self
    }
}

#[derive(Debug, thiserror::Error)]
pub enum FigureExtractError {
    #[error(transparent)]
    Store(#[from] FigureStoreError),
    #[error("not a figure source: {0}")]
    NotAFigureSource(String),
}

impl AdapterIdentity for FigureExtractor {
    fn name(&self) -> &str {
        "extractor-figure"
    }
    fn version(&self) -> StageVersion {
        StageVersion("0.1.0".into())
    }
    fn config_hash(&self) -> ConfigHash {
        ConfigHash("default".into())
    }
}

impl Extractor for FigureExtractor {
    type Error = FigureExtractError;

    fn extract(&self, doc: &Document) -> Result<ExtractedText, Self::Error> {
        let source = FigureSource::parse(&doc.source_id)
            .ok_or_else(|| FigureExtractError::NotAFigureSource(doc.source_id.0.clone()))?;
        let figures = FigureStore::open_read_only(&doc.path)?.figures(&source.resource)?;

        let mut offset = 0;
        let spans = figures
            .iter()
            .map(|figure| {
                let text = figure.searchable_text();
                let byte_range = offset..offset + text.len();
                offset = byte_range.end;
                TextSpan {
                    kind: SpanKind::Caption,
                    text,
                    page: Some(figure.page),
                    byte_range,
                }
            })
            .collect();
        Ok(ExtractedText { spans })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use figure_store::{FigureDraft, MediaType};
    use librarian_domain::{ContentType, SourceHash, SourceId};

    fn figure_doc(store: &std::path::Path, source_id: &str) -> Document {
        Document {
            source_id: SourceId(source_id.into()),
            source_hash: SourceHash("1234".into()),
            content_type: ContentType::Figure,
            path: store.to_path_buf(),
            work_id: None,
        }
    }

    #[test]
    fn each_figure_of_the_work_becomes_one_caption_span_with_its_page() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("figures.sqlite");
        let mut store = FigureStore::open(&path).unwrap();
        let draft = |page, caption: &str| FigureDraft {
            page,
            caption: caption.into(),
            media_type: MediaType::Jpeg,
            image: vec![0xFF, 0xD8, 0xFF, 0xE0],
        };
        store
            .replace_work("gqm", &[draft(6, "Figure 1"), draft(13, "Figure 2")])
            .unwrap();
        store.replace_work("ddd", &[draft(40, "Figure 3")]).unwrap();

        let extracted = FigureExtractor
            .extract(&figure_doc(&path, "software/figures/gqm"))
            .unwrap();

        let spans: Vec<(&str, Option<u32>)> = extracted
            .spans
            .iter()
            .map(|span| (span.text.as_str(), span.page))
            .collect();
        assert_eq!(spans, vec![("Figure 1", Some(6)), ("Figure 2", Some(13))]);
    }

    #[test]
    fn a_document_that_is_not_a_figure_source_is_refused() {
        let doc = figure_doc(
            std::path::Path::new("/data/corpus/software/figures.sqlite"),
            "software/markdown/gqm.md",
        );

        assert!(matches!(
            FigureExtractor.extract(&doc),
            Err(FigureExtractError::NotAFigureSource(_))
        ));
    }
}
