use figure_store::{caption_in, FigureSource};
use librarian_domain::{
    AdapterIdentity, Chunk, ChunkId, ChunkPayload, Chunker, ConfigHash, Document, ExtractedText,
    FigureMeta, Provenance, StageVersion, TextSpan,
};

/// One chunk per figure, taking the figure extractor's spans in reading order. The chunk index
/// is the figure's number, so a hit's `<source_id>#<index>` names the image to fetch.
#[derive(Default)]
pub struct FigureChunker;

impl FigureChunker {
    pub fn new() -> Self {
        Self
    }
}

#[derive(Debug, thiserror::Error)]
pub enum FigureChunkError {
    #[error("figure chunker: not a figure source: {0}")]
    NotAFigureSource(String),
}

impl AdapterIdentity for FigureChunker {
    fn name(&self) -> &str {
        "chunker-figure"
    }
    fn version(&self) -> StageVersion {
        StageVersion("0.1.0".into())
    }
    fn config_hash(&self) -> ConfigHash {
        ConfigHash("default".into())
    }
}

impl Chunker for FigureChunker {
    type Error = FigureChunkError;

    fn chunk(&self, doc: &Document, text: ExtractedText) -> Result<Vec<Chunk>, Self::Error> {
        let source = FigureSource::parse(&doc.source_id)
            .ok_or_else(|| FigureChunkError::NotAFigureSource(doc.source_id.0.clone()))?;
        Ok((1u32..)
            .zip(text.spans)
            .map(|(figure_number, span)| figure_chunk(doc, &source, figure_number, span))
            .collect())
    }
}

fn figure_chunk(
    doc: &Document,
    source: &FigureSource,
    figure_number: u32,
    span: TextSpan,
) -> Chunk {
    let page_label = span.page.map(|page| format!(", page {page}"));
    let locator = format!(
        "{}, figure {figure_number}{}",
        source.resource,
        page_label.unwrap_or_default()
    );
    Chunk {
        chunk_id: ChunkId(format!("{}#{figure_number}", doc.source_id.0)),
        source_id: doc.source_id.clone(),
        chunk_index: figure_number,
        payload: ChunkPayload::Figure(FigureMeta {
            paper_title: Some(source.resource.clone()),
            caption: caption_in(&span.text).to_string(),
            page: span.page,
            figure_number: Some(figure_number),
        }),
        text: format!("{locator}\n{}", span.text),
        provenance: Provenance::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use librarian_domain::{ContentType, SourceHash, SourceId, SpanKind};

    fn figure_doc(source_id: &str) -> Document {
        Document {
            source_id: SourceId(source_id.into()),
            source_hash: SourceHash("1234".into()),
            content_type: ContentType::Figure,
            path: "/data/corpus/software/figures.sqlite".into(),
            work_id: None,
        }
    }

    fn caption_span(text: &str, page: u32) -> TextSpan {
        TextSpan {
            kind: SpanKind::Caption,
            text: text.into(),
            page: Some(page),
            byte_range: 0..text.len(),
        }
    }

    #[test]
    fn each_figure_is_one_chunk_indexed_by_its_number() {
        let spans = vec![
            caption_span("Figure 1: Meta-model\n\nTwo panels joined by arrows.", 6),
            caption_span("Figure 2: Example", 13),
        ];

        let chunks = FigureChunker
            .chunk(&figure_doc("software/figures/gqm"), ExtractedText { spans })
            .unwrap();

        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[1].chunk_index, 2);
        assert_eq!(chunks[1].chunk_id.0, "software/figures/gqm#2");
        assert_eq!(
            chunks[0].text,
            "gqm, figure 1, page 6\nFigure 1: Meta-model\n\nTwo panels joined by arrows."
        );
    }

    #[test]
    fn a_figure_chunk_carries_its_caption_page_and_number() {
        let spans = vec![caption_span(
            "Figure 1: Meta-model\n\nTwo panels joined by arrows.",
            6,
        )];

        let chunks = FigureChunker
            .chunk(&figure_doc("software/figures/gqm"), ExtractedText { spans })
            .unwrap();

        match &chunks[0].payload {
            ChunkPayload::Figure(meta) => {
                assert_eq!(meta.caption, "Figure 1: Meta-model");
                assert_eq!(meta.page, Some(6));
                assert_eq!(meta.figure_number, Some(1));
                assert_eq!(meta.paper_title.as_deref(), Some("gqm"));
            }
            other => panic!("expected a figure payload, got {other:?}"),
        }
    }
}
