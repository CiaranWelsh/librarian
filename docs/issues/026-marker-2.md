# 026 Marker 2 for PDF extraction

Phase J (post-v1). The code is written on branch `feat/marker-2`, not committed and not released. It
depends on no other issue.

## Goal

The PDF extractor runs Marker 2 (2.2.1) in its accurate mode, for the text and for the figures. The
paper-library's extraction of every filed PDF moved to Marker 2 on 2026-12-06, and the librarian moves
with it so that one version makes everything. Nothing extracted with Marker 1 is made again.

## Why accurate mode and no other

Marker 2 has three modes that read a PDF, and two were tried on physics papers and dropped.

- Fast mode reads the PDF's own text. It wrote ten to the fourth as 104, turned display equations into
  loose characters and reported no figure blocks at all.
- Balanced mode sends only the hard pages to the large model. It lost 21 exponents inside the tables of
  one paper and found 2 of its 10 figures.
- Accurate mode has the large model (Surya 2.5) read every page. On that paper it kept every power of ten
  that Marker 1.10.2 had, got the hardest table right against the PDF and found 9 of the 10 figures, the
  tenth being written as a table. It took 70 s on turbo's GPU, where 1.10.2 took 1,158 s.

Accurate mode reads each page as a picture, so it can misspell a rare word, which Marker 1 never did on
a PDF with its own text. It misread 2 of about 10,400 prose words in that paper (multilice for
multislice).

## What changed in the code

- `marker_args` passes `--mode accurate` for both outputs and no longer passes `--disable_ocr` or the
  four batch sizes, which Marker 2 does not have. The batch sizes are gone from `MarkerConfig` and from
  `[ingest.marker]`. A config file that still holds them is read without error.
- `figures.rs` counts a `Diagram` block as a picture. Marker 2 labels many figures that way.
- `figures.rs` pairs pictures with captions itself. Marker 2 groups a Figure with the captions beside it
  but never a Diagram, so a caption between a diagram and the figure below it was grouped with the figure,
  and both figures came out wrong. The rules now take Marker's groups apart and apply its own rule (a
  caption within 5% of the page's height) with diagrams counted. A picture also takes the whole run of
  captions after it, each measured from the picture and the captions already taken, so a row of panel
  captions ("(a) ...", "(b) ...") and the main caption below it are kept. Over the 70 papers of the
  paper-library's validation, 719 of 841 figures got a caption naming their figure, and 41 had none.
- Maths in a caption, which Marker 2 writes in `<math>` tags, is kept as LaTeX between dollar signs.
- `extract_figures` reads `<output_dir>/<stem>/<stem>.json` when a conversion already left it there, as
  `extract` reuses the markdown. A Marker 2 run costs one full read of the PDF by the model, so one run
  should serve both. The paper-library's `scripts/marker_md_and_json.py` writes both from one conversion.

## What Marker 2 needs to run

Marker 2 sends pages to a model server. On an NVIDIA card it would start vLLM in Docker. Turbo runs the
same server natively, with no Docker, from `/data/marker2`.

- `/data/marker2/model-server start|stop|status` runs vLLM 0.25.1 on the GPU (6.3 of its 8 GB). Its source
  is `scripts/marker2-model-server` in the paper-library repository.
- `/data/marker2/venv` holds marker-pdf 2.2.1. The Marker 1.10.2 in `/data/miniconda3` is untouched.
- A `librarian` run that extracts PDFs on turbo needs these in its environment.
  `MARKER_BIN=/data/marker2/venv/bin/marker_single` picks Marker 2.
  `SURYA_INFERENCE_URL=http://127.0.0.1:8765/v1` and `SURYA_INFERENCE_BACKEND=vllm` point it at the
  running server, so that it does not try Docker.
  `XDG_CACHE_HOME=/data/marker2/cache`, `HF_HOME=/data/marker2/hf` and `TMPDIR=/data/marker2/tmp` keep its
  files off the home drive.
- On a Mac, Marker 2 starts llama.cpp's `llama-server` itself when it is on the PATH or named by
  `LLAMA_CPP_BINARY`.

## Left for the user

- Review and commit the branch. It is five source files, `CLAUDE.md`, the changelog and this note.
- Install the build on turbo (`cargo install --path crates/cli`) when the branch is accepted. Until then
  `~/.cargo/bin/librarian` is still 1.5.0 and still calls Marker 1.10.2 with the old options, which work.
  The paper-library's extraction uses its own build of this branch, `/data/paper-extraction/librarian`.
- The extractor's version string is still `0.2.0-marker`. Changing it would mark every PDF extracted with
  Marker 1 as stale, which is the re-ingest that is not wanted.
- The quality gate in `docs/quality-standard.md` has not been run with Marker 2 output. It is due before
  the first addition to a production collection that Marker 2 extracted.

## Test plan

- `cargo test -p adapter-extractor-pdf` and `cargo test -p librarian-cli` pass.
- On turbo, `figures build` over Marker 2's JSON of a 24-figure paper finds all 24 with their own captions.
