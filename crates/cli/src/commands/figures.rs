mod describe;

use std::path::{Path, PathBuf};

pub use describe::{cmd_figures_describe, DescriptionModel};
use figure_store::{FigureSource, FigureStore, MediaType};
use librarian_domain::SourceId;

use crate::commands::extract::parse_source_token;
use crate::commands::http::Daemon;
use crate::commands::ingest::pdf_extractor;
use crate::config::Config;

/// `librarian figure`: save the image of a figure hit and print the file's path, so an agent
/// can open it. `token` is the hit's `<source_id>#<index>`.
pub fn cmd_figure(daemon: &Daemon, token: &str, out: Option<&Path>) -> Result<(), String> {
    let (source_id, index) = parse_source_token(token);
    let (Some(source), Some(index)) = (FigureSource::parse(&SourceId(source_id.into())), index)
    else {
        return Err(format!(
            "{token} is not a figure hit; expected <collection>/figures/<resource>#<number>"
        ));
    };
    let index = index.to_string();
    let image = daemon
        .get_bytes("/v1/figure", &[("source_id", source_id), ("index", &index)])
        .map_err(|e| e.to_string())?;
    let media_type = MediaType::of_image(&image)
        .ok_or("the daemon sent an image that is neither JPEG nor PNG")?;
    let path = out.map(Path::to_path_buf).unwrap_or_else(|| {
        PathBuf::from(format!(
            "{}-figure-{index}.{}",
            source.resource,
            media_type.file_extension()
        ))
    });
    std::fs::write(&path, &image).map_err(|e| format!("write {}: {e}", path.display()))?;
    println!("{}", path.display());
    Ok(())
}

/// `librarian figures build`: extract each PDF's figures into the collection's figure store,
/// one line per PDF. A PDF already in the store is skipped unless `rebuild` is set, so an
/// interrupted run resumes where it stopped.
pub fn cmd_figures_build(config_path: &Path, input: &Path, rebuild: bool) -> Result<(), String> {
    let cfg = Config::load(config_path).map_err(|e| e.to_string())?;
    let pdf_dir = cfg.ingest.corpus_root.join(&cfg.collection).join("pdf");
    let store_path = FigureStore::path_in(&cfg.ingest.corpus_root, &cfg.collection);
    let mut store = FigureStore::open(&store_path).map_err(|e| e.to_string())?;
    let extractor = pdf_extractor(&cfg);

    let mut failures = 0;
    for pdf in pdfs_at(input) {
        let resource = resource_of(&pdf, &pdf_dir)?;
        if !rebuild && store.has_work(&resource).map_err(|e| e.to_string())? {
            println!("skip\tresource={resource}\treason=already built");
            continue;
        }
        match extractor.extract_figures(&pdf) {
            Ok(figures) => {
                store
                    .replace_work(&resource, &figures)
                    .map_err(|e| e.to_string())?;
                println!("ok\tresource={resource}\tfigures={}", figures.len());
            }
            Err(e) => {
                failures += 1;
                println!("fail\tresource={resource}\terror={e}");
            }
        }
    }
    if failures > 0 {
        return Err(format!("{failures} PDF(s) failed"));
    }
    Ok(())
}

fn pdfs_at(input: &Path) -> Vec<PathBuf> {
    let mut pdfs: Vec<PathBuf> = walkdir::WalkDir::new(input)
        .into_iter()
        .filter_map(Result::ok)
        .map(walkdir::DirEntry::into_path)
        .filter(|path| {
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
        })
        .collect();
    pdfs.sort();
    pdfs
}

/// A PDF's resource slug. Only PDFs placed at `<corpus>/pdf/<resource>.pdf` have one (LAYOUT.md).
fn resource_of(pdf: &Path, pdf_dir: &Path) -> Result<String, String> {
    let is_placed = pdf.parent() == Some(pdf_dir);
    match pdf.file_stem().and_then(|stem| stem.to_str()) {
        Some(stem) if is_placed => Ok(stem.to_string()),
        _ => Err(format!(
            "refusing {}: figures come only from PDFs placed in {} (see LAYOUT.md)",
            pdf.display(),
            pdf_dir.display()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_placed_pdf_s_resource_is_its_file_stem() {
        let resource = resource_of(
            Path::new("/data/corpus/software/pdf/architecture-domain-driven-design.pdf"),
            Path::new("/data/corpus/software/pdf"),
        );
        assert_eq!(resource.unwrap(), "architecture-domain-driven-design");
    }

    #[test]
    fn a_pdf_outside_the_collection_s_pdf_folder_is_refused() {
        let resource = resource_of(
            Path::new("/data/corpus/software/pdf/old/architecture-domain-driven-design.pdf"),
            Path::new("/data/corpus/software/pdf"),
        );
        assert!(resource.is_err());
    }
}
