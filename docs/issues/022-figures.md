# 022 — Figures: decide and implement-or-drop

**Phase:** J (post-v1) · **Status:** Decided 2026-11-06, implemented on `feat/figures` · **Deps:** 021

## Goal

Resolve the figure story honestly. Slice 017 shipped `ChunkPayload::Figure(FigureMeta)` + a `figure` named-vector slot in the indexer + a stub byte-hash multimodal embedder, but it never delivered the two pieces that make figures *real*:

1. A real PDF figure extractor (image XObject discovery via lopdf, paired with caption text via heuristic).
2. A real multimodal embedder (CLIP / Voyage-multimodal / etc.) instead of a SHA-256 stub.

After running 021, decide based on whether the particle-physics corpus actually has figure-bearing queries that would be answered better with figure vectors than text-only.

## Acceptance criteria — option A: implement

- New `adapter-extractor-multimodal` crate. Walks PDF pages via lopdf, finds Image XObjects, extracts bytes + format. Pairs each with the nearest "Figure N: …" caption text on the same page (heuristic — no need for spatial layout for v1).
- Returns figure records that the runner converts into `Chunk { payload: ChunkPayload::Figure(_), text: caption }`.
- New `adapter-embedder-multimodal-vendor` (or upgrade the stub) calling a real multimodal API. Voyage's image-text endpoint or a hosted CLIP — pick one based on availability/cost.
- Wired through the runner's dual-vector path (slice 020) — code+figure can co-exist, indexer's three-slot capability already supports it.
- Reference fixture: a figure-rich paper from the particle-physics corpus, ≥3 figures extracted with non-empty captions.

## Acceptance criteria — option B: drop

- `FigureMeta` and the `figure` slot stay in domain (cheap, future-compatible).
- `adapter-embedder-multimodal-stub` removed (or marked `#[deprecated]`).
- Slice 017's issue file rewritten to flag figures as v1.1 surface area, not v1.
- Roadmap updated.

## Test plan

If option A: integration test that ingests the reference paper, asserts ≥3 figure chunks with captions and `figure` named vector populated.
If option B: existing tests cleaned up; no new tests.

## Decision log

### 2026-11-06

Neither option fits as written. An agent using the library searches by text and then wants
to open the figure, so a figure has to be findable through words. Searching by
how an image looks isn't needed. The figure therefore gets a written description, and that
text is embedded on the existing `text` vector like any other chunk. Neither a multimodal
embedder nor the `figure` vector slot is used, and the stub embedder stays where it is,
unused.

Marker finds the figures, because it already recovers the PDFs' layout and its layout model
catches vector diagrams that image-XObject discovery would miss. It runs once per PDF in a
figure-only mode (JSON output, no OCR), since the text is already extracted. The figures go
into one SQLite store per collection, `<corpus>/figures.sqlite`, rather than loose files, on
the user's wish to keep the data in databases. Claude Code writes each description headless
on the user's subscription, which keeps generation off the API budgets as the roadmap
requires. `ChunkPayload::Figure(FigureMeta)` carries the caption, page and figure number.
The daemon serves an image at `/v1/figure`, and `librarian figure` saves it for an agent to
open.

The description model was chosen by retrieval rather than by reading. On 27 figures from
five software works, Opus wrote two short searches per figure from the image alone. Each
model's figure chunks then competed with those works' 2,696 text chunks and 673 other
figure captions. The right figure came back in the top five for 19% of searches with
captions alone, 67% with Haiku's descriptions and 78% with Sonnet's, so Sonnet writes them.

With all of software's figures ingested, the same kind of search competes with the whole
collection of 173,672 chunks, so the right figure reaches the top five less often, for 57% of
short searches and 86% of detailed ones. The other retrieval measures held, as
`docs/quality-standard.md` records.

An agent looking for a figure knows it wants one, so `librarian query --figures` searches the
figure chunks alone, and the right figure reaches the top five for 84% of short searches and
98% of detailed ones. Keyword search and reranking, the methods the literature points to, add
nothing measurable on top of that, so neither is built, as
`docs/research/figure-retrieval/FINDINGS.md` records.
