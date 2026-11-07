use librarian_domain::SourceId;

const FIGURES_SEGMENT: &str = "figures";

/// The index holds one work's figures as one source, `<collection>/figures/<resource>`,
/// whose chunk index is the figure's number.
#[derive(Debug, Clone, PartialEq)]
pub struct FigureSource {
    pub collection: String,
    pub resource: String,
}

impl FigureSource {
    pub fn source_id(&self) -> SourceId {
        SourceId(format!(
            "{}/{FIGURES_SEGMENT}/{}",
            self.collection, self.resource
        ))
    }

    /// The figure source a source id names, or `None` for any other kind of source.
    pub fn parse(source_id: &SourceId) -> Option<Self> {
        let mut segments = source_id.0.split('/');
        match (
            segments.next(),
            segments.next(),
            segments.next(),
            segments.next(),
        ) {
            (Some(collection), Some(FIGURES_SEGMENT), Some(resource), None)
                if is_slug(collection) && is_slug(resource) =>
            {
                Some(Self {
                    collection: collection.into(),
                    resource: resource.into(),
                })
            }
            _ => None,
        }
    }
}

/// The corpus slug rule (LAYOUT.md), which also keeps a parsed source from naming a path
/// outside the corpus.
fn is_slug(segment: &str) -> bool {
    !segment.is_empty()
        && segment
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_figure_source_survives_its_source_id_round_trip() {
        let source = FigureSource {
            collection: "software".into(),
            resource: "architecture-domain-driven-design".into(),
        };
        assert_eq!(
            source.source_id().0,
            "software/figures/architecture-domain-driven-design"
        );
        assert_eq!(FigureSource::parse(&source.source_id()), Some(source));
    }

    #[test]
    fn a_text_source_or_a_deeper_path_is_not_a_figure_source() {
        for other in [
            "software/markdown/architecture-domain-driven-design/chapter-1.md",
            "software/figures/architecture-domain-driven-design/1",
            "software/figures/",
            "../figures/secrets",
        ] {
            assert_eq!(
                FigureSource::parse(&SourceId(other.into())),
                None,
                "{other}"
            );
        }
    }
}
