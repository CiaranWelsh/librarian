use std::collections::HashMap;
use std::path::Path;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use figure_store::{FigureDraft, MediaType};
use serde_json::Value;

use crate::error::PdfExtractError;
use crate::extractor::{pdf_stem, MarkerOutput, PdfExtractor};

/// Smallest uncaptioned picture kept, in PDF points (1/72 inch). Smaller ones are icons and logos.
const MIN_UNCAPTIONED_WIDTH_PT: f64 = 150.0;
const MIN_UNCAPTIONED_HEIGHT_PT: f64 = 100.0;
/// Largest share of its page an uncaptioned picture may cover. Bigger ones are part-opener art.
const MAX_UNCAPTIONED_PAGE_SHARE: f64 = 0.7;

impl PdfExtractor {
    /// Runs marker over one PDF and returns its figures in reading order.
    pub fn extract_figures(&self, pdf: &Path) -> Result<Vec<FigureDraft>, PdfExtractError> {
        let stem = pdf_stem(pdf)?;
        let out_dir = tempfile::tempdir().map_err(PdfExtractError::Io)?;
        self.run_marker(MarkerOutput::FigureJson, pdf, out_dir.path())?;
        let json_path = out_dir.path().join(stem).join(format!("{stem}.json"));
        let json = std::fs::read(json_path).map_err(PdfExtractError::Io)?;
        let document: Value = serde_json::from_slice(&json)
            .map_err(|e| PdfExtractError::Marker(format!("unreadable json output: {e}")))?;
        figures_in(&document)
    }
}

/// Every captioned figure, and the uncaptioned pictures that look like diagrams rather than
/// icons, logos, page-sized art or running decorations repeated through the PDF.
fn figures_in(document: &Value) -> Result<Vec<FigureDraft>, PdfExtractError> {
    let mut candidates = Vec::new();
    for page in children(document) {
        let page_number = page_number(page)?;
        let page_area = area(bbox(page)?);
        collect(page, "", page_number, page_area, &mut candidates)?;
    }

    let mut repeats: HashMap<&[u8], usize> = HashMap::new();
    for candidate in &candidates {
        *repeats.entry(&candidate.image).or_default() += 1;
    }
    let kept: Vec<bool> = candidates
        .iter()
        .map(|candidate| candidate.is_figure(repeats[candidate.image.as_slice()]))
        .collect();

    candidates
        .into_iter()
        .zip(kept)
        .filter(|(_, is_kept)| *is_kept)
        .map(|(candidate, _)| candidate.into_draft())
        .collect()
}

enum BlockKind {
    Image,
    ImageGroup,
    Caption,
    Other,
}

impl BlockKind {
    fn of(block: &Value) -> Self {
        match block["block_type"].as_str() {
            Some("Figure" | "Picture") => Self::Image,
            Some("FigureGroup" | "PictureGroup") => Self::ImageGroup,
            Some("Caption") => Self::Caption,
            _ => Self::Other,
        }
    }
}

struct Candidate {
    page: u32,
    caption: String,
    width_pt: f64,
    height_pt: f64,
    page_share: f64,
    image: Vec<u8>,
}

impl Candidate {
    fn from_block(
        block: &Value,
        caption: &str,
        page: u32,
        page_area: f64,
    ) -> Result<Self, PdfExtractError> {
        let id = block["id"].as_str().unwrap_or_default();
        let encoded = block["images"][id]
            .as_str()
            .ok_or_else(|| PdfExtractError::Marker(format!("figure {id} has no image")))?;
        let image = BASE64
            .decode(encoded)
            .map_err(|e| PdfExtractError::Marker(format!("figure {id}: {e}")))?;
        let [x0, y0, x1, y1] = bbox(block)?;
        let (width_pt, height_pt) = (x1 - x0, y1 - y0);
        Ok(Self {
            page,
            caption: caption.to_string(),
            width_pt,
            height_pt,
            page_share: width_pt * height_pt / page_area,
            image,
        })
    }

    fn is_figure(&self, times_seen: usize) -> bool {
        let is_captioned = !self.caption.is_empty();
        let is_diagram_sized = self.width_pt >= MIN_UNCAPTIONED_WIDTH_PT
            && self.height_pt >= MIN_UNCAPTIONED_HEIGHT_PT
            && self.page_share <= MAX_UNCAPTIONED_PAGE_SHARE;
        is_captioned || (is_diagram_sized && times_seen == 1)
    }

    fn into_draft(self) -> Result<FigureDraft, PdfExtractError> {
        let media_type = MediaType::of_image(&self.image).ok_or_else(|| {
            PdfExtractError::Marker(format!(
                "figure on page {} is neither JPEG nor PNG",
                self.page
            ))
        })?;
        Ok(FigureDraft {
            page: self.page,
            caption: self.caption,
            media_type,
            image: self.image,
        })
    }
}

fn collect(
    block: &Value,
    caption: &str,
    page: u32,
    page_area: f64,
    candidates: &mut Vec<Candidate>,
) -> Result<(), PdfExtractError> {
    match BlockKind::of(block) {
        BlockKind::Image => {
            candidates.push(Candidate::from_block(block, caption, page, page_area)?)
        }
        BlockKind::ImageGroup => {
            let group_caption = caption_of(block);
            for child in children(block) {
                collect(child, &group_caption, page, page_area, candidates)?;
            }
        }
        BlockKind::Caption | BlockKind::Other => {
            for child in children(block) {
                collect(child, caption, page, page_area, candidates)?;
            }
        }
    }
    Ok(())
}

fn caption_of(group: &Value) -> String {
    children(group)
        .filter(|child| matches!(BlockKind::of(child), BlockKind::Caption))
        .map(|caption| plain_text(caption["html"].as_str().unwrap_or_default()))
        .collect::<Vec<_>>()
        .join(" ")
}

fn children(block: &Value) -> impl Iterator<Item = &Value> {
    block["children"].as_array().into_iter().flatten()
}

/// Marker ids look like `/page/5/Page/165` and count pages from 0; the store counts from 1.
fn page_number(page: &Value) -> Result<u32, PdfExtractError> {
    let id = page["id"].as_str().unwrap_or_default();
    id.split('/')
        .nth(2)
        .and_then(|index| index.parse::<u32>().ok())
        .map(|index| index + 1)
        .ok_or_else(|| PdfExtractError::Marker(format!("unexpected page id {id:?}")))
}

fn bbox(block: &Value) -> Result<[f64; 4], PdfExtractError> {
    let corners: Vec<f64> = block["bbox"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_f64)
        .collect();
    corners
        .try_into()
        .map_err(|_| PdfExtractError::Marker(format!("block {} has no bounding box", block["id"])))
}

fn area([x0, y0, x1, y1]: [f64; 4]) -> f64 {
    (x1 - x0) * (y1 - y0)
}

/// Marker writes captions as small HTML fragments such as `<p><b>Figure 1:</b> …</p>`.
fn plain_text(html: &str) -> String {
    let mut text = String::with_capacity(html.len());
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                text.push(' ');
            }
            _ if !in_tag => text.push(c),
            _ => {}
        }
    }
    let text = text
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn jpeg(marker: u8) -> Vec<u8> {
        vec![0xFF, 0xD8, 0xFF, 0xE0, marker]
    }

    fn document(pages: Vec<Value>) -> Value {
        json!({ "block_type": "Document", "children": pages })
    }

    fn page(index: u32, blocks: Vec<Value>) -> Value {
        json!({
            "id": format!("/page/{index}/Page/100"),
            "block_type": "Page",
            "bbox": [0.0, 0.0, 600.0, 800.0],
            "children": blocks,
        })
    }

    fn picture(id: &str, bbox: [f64; 4], image: &[u8]) -> Value {
        json!({
            "id": id,
            "block_type": "Picture",
            "bbox": bbox,
            "html": "",
            "images": { id: BASE64.encode(image) },
        })
    }

    fn captioned(figure: Value, caption_html: &str) -> Value {
        json!({
            "id": "/page/0/FigureGroup/101",
            "block_type": "FigureGroup",
            "bbox": [0.0, 0.0, 1.0, 1.0],
            "children": [
                figure,
                { "id": "/page/0/Caption/4", "block_type": "Caption", "bbox": [0.0, 0.0, 1.0, 1.0],
                  "html": caption_html },
            ],
        })
    }

    const DIAGRAM: [f64; 4] = [100.0, 100.0, 500.0, 350.0];
    const ICON: [f64; 4] = [100.0, 100.0, 140.0, 140.0];
    const WHOLE_PAGE: [f64; 4] = [0.0, 0.0, 590.0, 790.0];

    #[test]
    fn a_captioned_figure_keeps_its_caption_page_and_image() {
        let figure = picture("/page/4/Figure/3", ICON, &jpeg(1));
        let pdf = document(vec![page(
            4,
            vec![captioned(
                figure,
                "<p><b>Figure 1:</b> Components &amp; links</p>",
            )],
        )]);

        let figures = figures_in(&pdf).unwrap();

        assert_eq!(
            figures,
            vec![FigureDraft {
                page: 5,
                caption: "Figure 1: Components & links".into(),
                media_type: MediaType::Jpeg,
                image: jpeg(1),
            }]
        );
    }

    #[test]
    fn an_uncaptioned_picture_is_kept_only_when_diagram_sized() {
        let pdf = document(vec![page(
            0,
            vec![
                picture("/page/0/Picture/1", ICON, &jpeg(1)),
                picture("/page/0/Picture/2", DIAGRAM, &jpeg(2)),
            ],
        )]);

        let figures = figures_in(&pdf).unwrap();

        assert_eq!(figures.len(), 1);
        assert_eq!(figures[0].image, jpeg(2));
    }

    #[test]
    fn an_uncaptioned_picture_covering_most_of_its_page_is_dropped() {
        let pdf = document(vec![page(
            0,
            vec![picture("/page/0/Picture/1", WHOLE_PAGE, &jpeg(1))],
        )]);

        assert!(figures_in(&pdf).unwrap().is_empty());
    }

    #[test]
    fn an_uncaptioned_picture_repeated_through_the_pdf_is_dropped() {
        let pdf = document(vec![
            page(5, vec![picture("/page/5/Picture/0", DIAGRAM, &jpeg(7))]),
            page(13, vec![picture("/page/13/Picture/0", DIAGRAM, &jpeg(7))]),
        ]);

        assert!(figures_in(&pdf).unwrap().is_empty());
    }

    #[test]
    fn a_figure_without_an_image_is_an_error() {
        let mut figure = picture("/page/0/Figure/1", DIAGRAM, &jpeg(1));
        figure["images"] = json!({});
        let pdf = document(vec![page(0, vec![captioned(figure, "Figure 1")])]);

        assert!(matches!(figures_in(&pdf), Err(PdfExtractError::Marker(_))));
    }
}
