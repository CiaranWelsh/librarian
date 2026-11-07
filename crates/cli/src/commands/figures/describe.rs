use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex};

use figure_store::{FigureStore, FigureText};
use regex::Regex;
use serde_json::{json, Value};

use crate::config::Config;

/// Longest description asked for, so a figure's caption and description fit one chunk.
const MAX_DESCRIPTION_CHARS: usize = 1200;
/// Longest citing paragraph handed to the model as context.
const MAX_CITING_PARAGRAPH_CHARS: usize = 1500;
/// The whole answer the model gives for an image with no technical content.
const DECORATIVE_ANSWER: &str = "DECORATIVE";

/// The Claude models a description can be written with, by their Claude Code aliases.
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum DescriptionModel {
    Haiku,
    Sonnet,
    Opus,
}

impl DescriptionModel {
    fn alias(self) -> &'static str {
        match self {
            Self::Haiku => "haiku",
            Self::Sonnet => "sonnet",
            Self::Opus => "opus",
        }
    }
}

/// One figure to describe: which it is and the prompt that asks for its description.
struct DescriptionJob {
    resource: String,
    number: u32,
    prompt: String,
}

/// `librarian figures describe`: write a description for each figure that has none, asking
/// Claude Code headless on the user's subscription to look at the image, and remove the
/// figures it finds decorative. `workers` calls run at once. With `trial_out` the answers go
/// to that JSONL file instead of the store, for comparing models. A failed call stops the
/// run; what was already written stays, so the next run carries on.
pub fn cmd_figures_describe(
    config_path: &Path,
    model: DescriptionModel,
    sample: Option<usize>,
    trial_out: Option<&Path>,
    workers: usize,
) -> Result<(), String> {
    let cfg = Config::load(config_path).map_err(|e| e.to_string())?;
    let store_path = FigureStore::path_in(&cfg.ingest.corpus_root, &cfg.collection);
    let mut store = FigureStore::open(&store_path).map_err(|e| e.to_string())?;
    let markdown_dir = cfg
        .ingest
        .corpus_root
        .join(&cfg.collection)
        .join("markdown");
    let figures = evenly_spaced(store.undescribed().map_err(|e| e.to_string())?, sample);
    let mut trial = trial_out
        .map(|path| std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display())))
        .transpose()?;

    let mut citations = WorkCitations::default();
    let jobs: Vec<DescriptionJob> = figures
        .into_iter()
        .map(|(resource, figure)| {
            let citing_paragraph =
                citations.citing_paragraph(&markdown_dir, &resource, &figure.caption);
            let prompt = description_prompt(&resource, &figure, citing_paragraph);
            DescriptionJob {
                resource,
                number: figure.number,
                prompt,
            }
        })
        .collect();

    let queue = Mutex::new(jobs.into_iter());
    let stop = AtomicBool::new(false);
    let (answer_sender, answers) = mpsc::channel();
    // Removing a figure renumbers its work's later figures, so removals wait until no
    // answer for that work can still arrive.
    let mut decorative: Vec<(String, u32)> = Vec::new();
    let mut first_failure: Option<String> = None;
    std::thread::scope(|scope| -> Result<(), String> {
        for _ in 0..workers.max(1) {
            let answer_sender = answer_sender.clone();
            let (queue, stop, store_path) = (&queue, &stop, &store_path);
            scope.spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let Some(job) = queue.lock().expect("no worker panics holding it").next()
                    else {
                        break;
                    };
                    let answer = describe(store_path, model, &job);
                    if answer_sender.send((job, answer)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(answer_sender);

        for (job, answer) in answers {
            let description = match answer {
                Ok(description) => description,
                Err(failure) => {
                    stop.store(true, Ordering::Relaxed);
                    first_failure.get_or_insert(failure);
                    continue;
                }
            };
            let figure = format!("{}#{}", job.resource, job.number);
            let is_decorative = description == DECORATIVE_ANSWER;
            match trial.as_mut() {
                Some(file) => {
                    let line = json!({
                        "figure": figure,
                        "model": model.alias(),
                        "description": description,
                    });
                    writeln!(file, "{line}").map_err(|e| e.to_string())?;
                }
                None if is_decorative => decorative.push((job.resource, job.number)),
                None => store
                    .set_description(&job.resource, job.number, &description)
                    .map_err(|e| e.to_string())?,
            }
            if is_decorative {
                println!("dropped\tfigure={figure}\treason=decorative");
            } else {
                println!("ok\tfigure={figure}\tchars={}", description.chars().count());
            }
        }
        Ok(())
    })?;

    // Last number first within a work, so each removal leaves the numbers still to remove
    // where they were.
    decorative.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    for (resource, number) in &decorative {
        store
            .remove_figure(resource, *number)
            .map_err(|e| e.to_string())?;
    }
    match first_failure {
        Some(failure) => Err(failure),
        None => Ok(()),
    }
}

/// Describes one figure in a workspace of its own, so workers never share an image file.
fn describe(
    store_path: &Path,
    model: DescriptionModel,
    job: &DescriptionJob,
) -> Result<String, String> {
    let store = FigureStore::open_read_only(store_path).map_err(|e| e.to_string())?;
    let image = store
        .image(&job.resource, job.number)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("{}#{} vanished from the store", job.resource, job.number))?;
    let workspace = tempfile::tempdir().map_err(|e| e.to_string())?;
    let image_name = format!("figure.{}", image.media_type.file_extension());
    std::fs::write(workspace.path().join(&image_name), &image.bytes).map_err(|e| e.to_string())?;
    let prompt = format!(
        "Open the image file {image_name} with the Read tool and study it.\n\n{}",
        job.prompt
    );
    claude_code_answer(model, &prompt, workspace.path())
}

/// `count` figures spread evenly through `figures`, or all of them.
fn evenly_spaced<T>(figures: Vec<T>, count: Option<usize>) -> Vec<T> {
    match count {
        Some(count) if count < figures.len() => {
            let step = figures.len() as f64 / count as f64;
            let wanted: Vec<usize> = (0..count).map(|i| (i as f64 * step) as usize).collect();
            figures
                .into_iter()
                .enumerate()
                .filter(|(index, _)| wanted.contains(index))
                .map(|(_, figure)| figure)
                .collect()
        }
        _ => figures,
    }
}

/// What the model is told about a figure. The worker that describes it adds which image file
/// to open, because only it knows the image's format.
fn description_prompt(
    resource: &str,
    figure: &FigureText,
    citing_paragraph: Option<String>,
) -> String {
    let caption = if figure.caption.is_empty() {
        "(none)"
    } else {
        &figure.caption
    };
    let citing_paragraph = citing_paragraph.unwrap_or_else(|| "(none found)".into());
    format!(
        "You are describing one figure from a technical book or paper so that a reader \
         searching a reference library by text can find it.\n\n\
         Work: {resource}, page {page}.\n\
         Caption: {caption}\n\
         Text that cites it: {citing_paragraph}\n\n\
         Write one plain paragraph of at most {MAX_DESCRIPTION_CHARS} characters. Say what kind \
         of figure it is (for example a class diagram, a sequence diagram, a block diagram, a \
         plot or a table), name its labelled parts and how they connect, or what its axes and \
         curves show, and say what the figure is meant to convey. Use the figure's own terms. \
         Do not repeat the caption and write nothing but the paragraph.\n\n\
         If the image carries no technical content, such as cover art, a picture of a person, \
         an ornament or a logo, reply with exactly {DECORATIVE_ANSWER} and nothing else.",
        page = figure.page,
    )
}

/// Runs Claude Code headless in `workspace` with only the Read tool and returns its answer.
/// Safe mode leaves out the user's CLAUDE.md, hooks, skills and MCP servers, which would
/// otherwise cost tokens on every figure and change how the descriptions are written, while
/// still signing in with the subscription.
fn claude_code_answer(
    model: DescriptionModel,
    prompt: &str,
    workspace: &Path,
) -> Result<String, String> {
    let output = Command::new("claude")
        .args(["-p", prompt, "--model", model.alias()])
        .args(["--safe-mode", "--no-session-persistence"])
        .args(["--tools", "Read", "--allowedTools", "Read"])
        .args(["--output-format", "json"])
        .current_dir(workspace)
        .output()
        .map_err(|e| format!("could not run claude: {e}"))?;
    let reply: Value = serde_json::from_slice(&output.stdout).map_err(|e| {
        let stderr = String::from_utf8_lossy(&output.stderr);
        format!("claude gave no JSON ({e}): {stderr}")
    })?;
    let answer = reply["result"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_string();
    if reply["is_error"].as_bool().unwrap_or(true) || answer.is_empty() {
        return Err(format!("claude could not describe the figure: {answer}"));
    }
    Ok(answer)
}

/// The paragraphs of each work's markdown, read once per work.
#[derive(Default)]
struct WorkCitations {
    resource: String,
    paragraphs: Vec<String>,
}

impl WorkCitations {
    /// The first paragraph of the work that cites the caption's figure label, such as
    /// "Figure 2.1", other than the caption itself.
    fn citing_paragraph(
        &mut self,
        markdown_dir: &Path,
        resource: &str,
        caption: &str,
    ) -> Option<String> {
        if self.resource != resource {
            self.resource = resource.to_string();
            self.paragraphs = work_paragraphs(markdown_dir, resource);
        }
        let (label, caption_text) = figure_label(caption)?;
        let citation = Regex::new(&format!(
            r"(?i)\bfig(?:ure)?\.?\s*{}\b",
            regex::escape(&label)
        ))
        .expect("an escaped label makes a valid pattern");
        let is_the_caption = |paragraph: &str| {
            let plain: String = paragraph
                .chars()
                .filter(|c| !matches!(c, '*' | '_'))
                .collect();
            !caption_text.is_empty() && plain.contains(&caption_text)
        };
        self.paragraphs
            .iter()
            .find(|paragraph| citation.is_match(paragraph) && !is_the_caption(paragraph))
            .map(|paragraph| paragraph.chars().take(MAX_CITING_PARAGRAPH_CHARS).collect())
    }
}

/// A caption's label number and the text after it: ("2.1", "Overview of …") for
/// "FIGURE 2.1 Overview of …" or ("3", "Jet pT") for "Fig. 3: Jet pT".
fn figure_label(caption: &str) -> Option<(String, String)> {
    let label = Regex::new(r"(?i)^\s*fig(?:ure)?\.?\s*(\d+(?:[.\-]\d+)*)[\s:.]*(.*)$")
        .expect("the label pattern is valid");
    label
        .captures(caption)
        .map(|captures| (captures[1].to_string(), captures[2].trim().to_string()))
}

/// The blank-line paragraphs of `<resource>.md` or of every chapter in `<resource>/`.
fn work_paragraphs(markdown_dir: &Path, resource: &str) -> Vec<String> {
    let single = markdown_dir.join(format!("{resource}.md"));
    let files: Vec<PathBuf> = if single.is_file() {
        vec![single]
    } else {
        let mut chapters: Vec<PathBuf> = walkdir::WalkDir::new(markdown_dir.join(resource))
            .into_iter()
            .filter_map(Result::ok)
            .map(walkdir::DirEntry::into_path)
            .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
            .collect();
        chapters.sort();
        chapters
    };
    files
        .iter()
        .filter_map(|file| std::fs::read_to_string(file).ok())
        .flat_map(|text| {
            text.split("\n\n")
                .map(|paragraph| paragraph.trim().to_string())
                .filter(|paragraph| !paragraph.is_empty())
                .collect::<Vec<_>>()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_caption_s_label_is_its_figure_number_and_the_text_after_it() {
        assert_eq!(
            figure_label("FIGURE 2.1 Overview of the design activity"),
            Some(("2.1".into(), "Overview of the design activity".into()))
        );
        assert_eq!(
            figure_label("Fig. 3: Jet pT"),
            Some(("3".into(), "Jet pT".into()))
        );
        assert_eq!(figure_label("A utility tree"), None);
    }

    #[test]
    fn the_citing_paragraph_is_the_first_mention_other_than_the_caption() {
        let markdown = tempfile::tempdir().unwrap();
        std::fs::write(
            markdown.path().join("dsa.md"),
            "Figure 2.10 is elsewhere.\n\n\
             **FIGURE 2.1** Overview of the design activity\n\n\
             Figure 2.1 shows that design is iterative.\n\n\
             As Figure 2.1 shows again.",
        )
        .unwrap();
        let mut citations = WorkCitations::default();

        let paragraph = citations.citing_paragraph(
            markdown.path(),
            "dsa",
            "FIGURE 2.1 Overview of the design activity",
        );

        assert_eq!(
            paragraph.as_deref(),
            Some("Figure 2.1 shows that design is iterative.")
        );
    }

    #[test]
    fn a_sample_is_spread_evenly_through_the_figures() {
        let figures: Vec<u32> = (1..=10).collect();
        assert_eq!(evenly_spaced(figures, Some(3)), vec![1, 4, 7]);
    }
}
