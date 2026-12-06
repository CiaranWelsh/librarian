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
/// Farthest a caption may lie from a picture and still be its caption, as a share of the page's
/// height. Marker groups a figure with its caption by the same distance.
const MAX_CAPTION_GAP_PAGE_SHARE: f64 = 0.05;

impl PdfExtractor {
    /// Returns one PDF's figures in reading order. They come from marker's JSON for the PDF, which
    /// is read from the durable output folder when a conversion already left it there, as the
    /// markdown is. Marker 2 reads every page with its large model, so a second run costs as much
    /// as the first.
    pub fn extract_figures(&self, pdf: &Path) -> Result<Vec<FigureDraft>, PdfExtractError> {
        let stem = pdf_stem(pdf)?;
        let json_in = |out_dir: &Path| out_dir.join(stem).join(format!("{stem}.json"));
        let kept = self.config.output_dir.as_deref().map(json_in);
        let json = match kept.filter(|json| json.exists()) {
            Some(kept) => std::fs::read(kept),
            None => {
                let out_dir = tempfile::tempdir().map_err(PdfExtractError::Io)?;
                self.run_marker(MarkerOutput::FigureJson, pdf, out_dir.path())?;
                std::fs::read(json_in(out_dir.path()))
            }
        }
        .map_err(PdfExtractError::Io)?;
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
        collect(page, page_number, bbox(page)?, &mut candidates)?;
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
            Some("Figure" | "Picture" | "Diagram") => Self::Image,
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
        page_box: [f64; 4],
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
            page_share: width_pt * height_pt / area(page_box),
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

/// Finds the pictures under a block and gives each its caption. Marker 2 groups a Figure or a
/// Picture with the captions beside it but never a Diagram, so a caption between a diagram and a
/// figure ends up grouped with the figure below it. Marker's groups are therefore taken apart and
/// its grouping rule is applied again here with diagrams counted.
fn collect(
    block: &Value,
    page: u32,
    page_box: [f64; 4],
    candidates: &mut Vec<Candidate>,
) -> Result<(), PdfExtractError> {
    let siblings: Vec<&Value> = children(block)
        .flat_map(|child| match BlockKind::of(child) {
            BlockKind::ImageGroup => children(child).collect(),
            _ => vec![child],
        })
        .collect();
    let mut taken = Vec::new();
    for (index, child) in siblings.iter().enumerate() {
        if matches!(BlockKind::of(child), BlockKind::Image) {
            let caption = captions_beside(&siblings, index, page_box, &mut taken)?;
            candidates.push(Candidate::from_block(child, &caption, page, page_box)?);
        } else {
            collect(child, page, page_box, candidates)?;
        }
    }
    Ok(())
}

/// A picture's caption, from the caption just before it and the run of captions after it. Each
/// must lie within marker's own distance for a caption, measured from the picture and the
/// captions already taken, so a main caption below a row of "(a) ..." and "(b) ..." captions is
/// taken too. A caption an earlier picture took is not taken again.
fn captions_beside(
    siblings: &[&Value],
    picture: usize,
    page_box: [f64; 4],
    taken: &mut Vec<usize>,
) -> Result<String, PdfExtractError> {
    let [_, page_top, _, page_bottom] = page_box;
    let max_gap = MAX_CAPTION_GAP_PAGE_SHARE * (page_bottom - page_top);
    let caption_box_near =
        |index: usize, from: [f64; 4]| -> Result<Option<[f64; 4]>, PdfExtractError> {
            let Some(neighbour) = siblings.get(index) else {
                return Ok(None);
            };
            if !matches!(BlockKind::of(neighbour), BlockKind::Caption) {
                return Ok(None);
            }
            let caption_box = bbox(neighbour)?;
            Ok((gap(from, caption_box) < max_gap).then_some(caption_box))
        };
    let picture_box = bbox(siblings[picture])?;
    let mut captions = Vec::new();
    let before = picture
        .checked_sub(1)
        .filter(|index| !taken.contains(index));
    if let Some(index) = before {
        if caption_box_near(index, picture_box)?.is_some() {
            captions.push(index);
        }
    }
    let mut reach = picture_box;
    for index in picture + 1.. {
        let Some(caption_box) = caption_box_near(index, reach)? else {
            break;
        };
        captions.push(index);
        reach = union(reach, caption_box);
    }
    taken.extend(&captions);
    let texts: Vec<String> = captions
        .iter()
        .map(|&index| plain_text(siblings[index]["html"].as_str().unwrap_or_default()))
        .collect();
    Ok(texts.join(" "))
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

/// The shortest distance between two boxes, 0 when they touch or overlap.
fn union([ax0, ay0, ax1, ay1]: [f64; 4], [bx0, by0, bx1, by1]: [f64; 4]) -> [f64; 4] {
    [ax0.min(bx0), ay0.min(by0), ax1.max(bx1), ay1.max(by1)]
}

fn gap([ax0, ay0, ax1, ay1]: [f64; 4], [bx0, by0, bx1, by1]: [f64; 4]) -> f64 {
    let across = (bx0 - ax1).max(ax0 - bx1).max(0.0);
    let down = (by0 - ay1).max(ay0 - by1).max(0.0);
    across.hypot(down)
}

/// Marker writes captions as small HTML fragments such as `<p><b>Figure 1:</b> …</p>`. Marker 2
/// writes maths as LaTeX inside `<math>` tags, which is kept between dollar signs.
fn plain_text(html: &str) -> String {
    let mut text = String::with_capacity(html.len());
    let mut tag: Option<String> = None;
    for c in html.chars() {
        match (c, &mut tag) {
            ('<', None) => tag = Some(String::new()),
            ('>', Some(name)) => {
                let is_maths = name.trim_start_matches('/').starts_with("math");
                text.push(if is_maths { '$' } else { ' ' });
                tag = None;
            }
            (_, Some(name)) => name.push(c),
            (_, None) => text.push(c),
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
        let [left, _, right, bottom] = bbox(&figure).unwrap();
        json!({
            "id": "/page/0/FigureGroup/101",
            "block_type": "FigureGroup",
            "bbox": [0.0, 0.0, 1.0, 1.0],
            "children": [
                figure,
                { "id": "/page/0/Caption/4", "block_type": "Caption",
                  "bbox": [left, bottom + 10.0, right, bottom + 30.0], "html": caption_html },
            ],
        })
    }

    fn diagram(id: &str, bbox: [f64; 4], image: &[u8]) -> Value {
        let mut block = picture(id, bbox, image);
        block["block_type"] = json!("Diagram");
        block
    }

    fn caption(bbox: [f64; 4], html: &str) -> Value {
        json!({ "id": "/page/0/Caption/5", "block_type": "Caption", "bbox": bbox, "html": html })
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
    fn maths_in_a_caption_is_kept_as_latex_between_dollar_signs() {
        let caption = r#"<p>Source size <math display="inline">\sigma_f</math> blurs it</p>"#;

        assert_eq!(plain_text(caption), r"Source size $\sigma_f$ blurs it");
    }

    #[test]
    fn a_diagram_takes_the_caption_just_below_it() {
        let pdf = document(vec![page(
            0,
            vec![
                diagram("/page/0/Diagram/4", ICON, &jpeg(1)),
                caption([100.0, 150.0, 500.0, 180.0], "<p>Figure 2. The probe</p>"),
            ],
        )]);

        let figures = figures_in(&pdf).unwrap();

        assert_eq!(figures.len(), 1);
        assert_eq!(figures[0].caption, "Figure 2. The probe");
    }

    #[test]
    fn a_main_caption_below_a_panel_s_caption_is_taken_too() {
        let pdf = document(vec![page(
            0,
            vec![
                picture("/page/0/Figure/4", ICON, &jpeg(1)),
                caption([100.0, 150.0, 500.0, 165.0], "<p>(b) After the cut</p>"),
                caption([100.0, 175.0, 500.0, 205.0], "<p>Figure 7. Two frames</p>"),
            ],
        )]);

        let figures = figures_in(&pdf).unwrap();

        assert_eq!(figures[0].caption, "(b) After the cut Figure 7. Two frames");
    }

    #[test]
    fn a_main_caption_below_a_row_of_panel_captions_is_taken_too() {
        let pdf = document(vec![page(
            0,
            vec![
                picture("/page/0/Figure/4", [100.0, 40.0, 500.0, 140.0], &jpeg(1)),
                caption([100.0, 150.0, 200.0, 165.0], "<p>(a) Coronal</p>"),
                caption([400.0, 150.0, 500.0, 165.0], "<p>(b) Axial</p>"),
                caption([100.0, 175.0, 500.0, 205.0], "<p>Figure 5. Two slices</p>"),
            ],
        )]);

        let figures = figures_in(&pdf).unwrap();

        assert_eq!(
            figures[0].caption,
            "(a) Coronal (b) Axial Figure 5. Two slices"
        );
    }

    #[test]
    fn a_caption_far_from_a_diagram_is_not_its_caption() {
        let pdf = document(vec![page(
            0,
            vec![
                diagram("/page/0/Diagram/4", ICON, &jpeg(1)),
                caption(
                    [100.0, 400.0, 500.0, 430.0],
                    "<p>Figure 3. Something else</p>",
                ),
            ],
        )]);

        assert!(figures_in(&pdf).unwrap().is_empty());
    }

    #[test]
    fn a_caption_marker_grouped_with_the_figure_below_it_stays_with_the_diagram_above() {
        let mut group = captioned(
            picture("/page/0/Figure/7", [100.0, 190.0, 140.0, 230.0], &jpeg(2)),
            "<p>Figure 3. The detector</p>",
        );
        let children = group["children"].as_array_mut().unwrap();
        children.insert(
            0,
            caption([100.0, 150.0, 500.0, 180.0], "<p>Figure 2. The probe</p>"),
        );
        let pdf = document(vec![page(
            0,
            vec![diagram("/page/0/Diagram/4", ICON, &jpeg(1)), group],
        )]);

        let figures = figures_in(&pdf).unwrap();

        let found: Vec<(&[u8], &str)> = figures
            .iter()
            .map(|figure| (figure.image.as_slice(), figure.caption.as_str()))
            .collect();
        assert_eq!(
            found,
            vec![
                (jpeg(1).as_slice(), "Figure 2. The probe"),
                (jpeg(2).as_slice(), "Figure 3. The detector"),
            ]
        );
    }

    #[test]
    fn figures_are_read_from_a_json_already_in_the_durable_output_folder() {
        let out = tempfile::tempdir().unwrap();
        let folder = out.path().join("Paper");
        std::fs::create_dir_all(&folder).unwrap();
        let figure = picture("/page/0/Figure/3", ICON, &jpeg(1));
        let pdf = document(vec![page(0, vec![captioned(figure, "Figure 1")])]);
        std::fs::write(folder.join("Paper.json"), pdf.to_string()).unwrap();
        let extractor = PdfExtractor::new()
            .with_marker_bin("/no/marker/here")
            .with_config(crate::MarkerConfig {
                output_dir: Some(out.path().to_path_buf()),
                ..Default::default()
            });

        let figures = extractor
            .extract_figures(Path::new("/x/Paper.pdf"))
            .unwrap();

        assert_eq!(figures.len(), 1);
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
