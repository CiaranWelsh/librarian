# Changelog

All notable changes to the librarian CLI are recorded here. Format loosely follows
[Keep a Changelog](https://keepachangelog.com/); versions track `crates/cli`.

## [1.6.0] - 2026-12-06

### Changed

- The PDF extractor runs Marker 2 (2.2.1) in its accurate mode, for the text and for the
  figures (issue 026). Marker 2 has no batch sizes, so `recognition_batch_size`,
  `detection_batch_size`, `layout_batch_size` and `table_rec_batch_size` under
  `[ingest.marker]` are ignored. Marker 2 needs its model server, which it starts itself or
  finds through `SURYA_INFERENCE_URL`.
- `librarian figures build` counts Marker 2's diagrams as figures and pairs each picture with
  the caption beside it itself, because Marker 2 gives a diagram's caption to the figure below
  it. A picture takes the run of captions after it, each within reach of the picture and the
  captions already taken, so panel captions such as "(a) ..." and "(b) ..." and the main
  caption below them all go with it. Maths in a caption is kept as LaTeX between dollar signs.
  It also reads Marker's JSON from `[ingest.marker] output_dir` when a conversion already
  left it there, so one Marker run can serve the text and the figures.
- Nothing extracted with Marker 1 is made again. The extractor's version string is unchanged.

## [1.5.0] - 2026-11-07

### Added

- Figures become searchable and can be opened (issue 022). Each collection keeps its figures
  in one store, `<corpus>/figures.sqlite`, with each figure's image, page, caption and a
  written description. A figure is found through its description and fetched by its key.
- `librarian figures build --config <figures.toml> <pdf or folder>` runs Marker over PDFs
  in figure-only mode (JSON output, no OCR) and fills the store. It keeps captioned figures
  and the uncaptioned pictures big enough to be diagrams, and drops icons, page-sized art and
  pictures repeated through a PDF. A PDF already in the store is skipped unless `--rebuild`.
- `librarian figures describe --config <figures.toml>` has Claude Code, headless in safe mode
  on the user's subscription, describe every figure that has no description yet, and
  removes the ones it judges decorative. `--model` picks the model (Sonnet by default) and
  `--workers` runs several calls at once. `--sample` and `--trial-out` describe a spread of
  figures into a file instead of the store, for comparing models. A failed call stops the
  run, and the next run carries on from where it stopped.
- The figure extractor and chunker (`[ingest] extractor = "figure"` with
  `content_type = "figure"`) ingest each fully described work as the source
  `<corpus>/figures/<resource>`, one chunk per figure, with the figure's number as the chunk
  index. Works still being described are skipped and listed.
- The daemon serves a figure's image at `GET /v1/figure?source_id=<source>&index=<number>`,
  keyed like the other `/v1` routes. It reads the store under `corpus_root` in its config,
  which defaults to `/data/corpus`. `librarian figure "<source>#<number>"` saves the image to
  a file and prints the file's path.
- `librarian query --figures` searches a collection's figures alone, so they don't have to
  compete with its text chunks. The query tip and `--help` point at `figure` for figure hits.
- The shareable `rag-librarian` skill covers figure search and fetch, with the agent tasks
  and grader that checked it in `claude-skills/rag-librarian/evals/`.

### Changed

- The recursive and blank-line chunkers share one `ChunkPayload::for_text` instead of
  keeping a copy each.

### Removed

- The per-collection MCP server `librarian-collection` (`crates/server`) and the fleet
  commands that launched it, `librarian start`, `stop` and `restart`, along with the fleet
  form of `librarian status`. Every client searches through the CLI over the daemon, so
  `--config` is now required on `status`.

## [1.4.0] - 2026-10-14

### Added

- **`librarian list`** shows the collections the daemon serves, with each one's document
  and chunk counts. It reads `/v1/collections` and `/v1/documents`, so the daemon is
  unchanged. Supports `--json`, `--daemon` and `--timeout`. Document counts fetch each
  collection's full source list, so the command takes a couple of seconds.

### Notes

- There is no 1.3.0 release. The `v1.3.0` tag (2026-06-09) marks the merge of the CLI UX
  overhaul (issue 037), which shipped in 1.2.0, and it stays where it was published.

## [1.2.0] - 2026-07-10

### Added

- **Public keyed access (issue 032, `feat/serving`).** The query daemon now supports
  bearer-key auth with per-key token-bucket rate limits: keys in `~/.librarian/keys.toml`
  (hot-reloaded on save, no restart), fail-closed on `/v1/*`, `/healthz` open. The CLI
  sends `Authorization: Bearer $LIBRARIAN_KEY` when set. Deployed: the library is served
  read-only at **`https://rag-librarian.com`** (Cloudflare Tunnel → keyed daemon on
  turbo:6701, systemd-supervised); the tailnet daemon is unchanged in behaviour once a
  key is exported. Onboarding + security model: `docs/runbooks/colleague-access.md`.
- **JSONL access log** on the daemon (traffic monitoring without a telemetry stack):
  one line per `/v1` request — ts, route, status, ms, user, plus collection/confidence
  (and query text, suppressible) for searches. Opt-in via `[access_log]` in the serve
  config; auth rejects are logged userless. Analysis = `jq`; issue 033's telemetry
  design is deferred and can consume the same lines later.
- **CLI UX overhaul (issue 037).** Shared daemon client with request timeouts and typed
  what/why/fix error messages; `LIBRARIAN_DAEMON` env + XDG config precedence;
  `extract` accepts `source_id#idx` tokens with `--context`; `--json` output;
  TTY-aware color (`NO_COLOR` honoured) with match highlighting; `--quiet`/`--verbose`;
  shell completions.

### Notes

- `query-daemon` crate bumped to 1.1.0. A daemon built from this version **requires**
  keys: with no `keys.toml`, all `/v1` requests 401 (fail-closed by design). Export
  `LIBRARIAN_KEY` on tailnet clients before upgrading a previously open daemon.

## [1.1.1] - 2026-06-14

### Fixed

- `snapshot` / `restore` now target qdrant's **REST** API. The REST base is derived
  from the configured gRPC `url` (port `6334 → 6333`, qdrant's default offset), with
  an optional `[qdrant] rest_url` to override non-standard deployments. Previously the
  snapshotter issued REST calls against the gRPC port and always failed.

## [1.1.0] - 2026-06-14

### Added

- **`librarian add <path> --to <collection>` — quality-gated single-resource ingestion.**
  One ergonomic command to add a PDF, ebook, HTML, code, or markdown file to a collection,
  with quality protection as the organising principle:
  - **Preview by default** (no `--commit`): infer type, derive the canonical path, extract and
    chunk in memory, and report an intrinsic-quality verdict — Gate 1 (`garble_signal` +
    section classification) plus chunk-count and fragment-rate — **writing nothing**. A garbled
    extraction aborts unless `--force`.
  - **`--commit`** places the file at its canonical corpus path and ingests it by reusing the
    existing pipeline. PDFs follow the decoupled flow (issue 029): Marker runs once to produce
    durable markdown, which is ingested via the text extractor (never re-Markered on re-ingest);
    in-place types (ebook/html/code/markdown) are ingested directly.
  - **Gate 2** runs after a successful commit: it measures retrieval health against the
    collection's golden probe set through the daemon, compares to the recorded JSONL history with
    a statistical regression test (mean ± k·σ with an absolute noise floor), and **auto-rolls-back**
    a regressing addition (removes the points and the placed files). It **fails open** with a loud
    warning when there is no golden set or the daemon is unreachable.
  - **Idempotency**: an already-present resource is skipped (`--force` re-adds).
  - **`--undo <source_id>`** reverses an add (removes points, the placed file, and an archived
    raw PDF). Plus `--shelf`, `--slug`, `--move`, and `--json` output.

- **Canonical relative source_ids and corpus layout (ADR-0007).** Ingest now enforces
  `<corpus_root>/<type>/<resource>` relative source_ids via `canonical_source_id`, so a corpus
  is portable across machines and the layout is consistent and traceable.

### Fixed

- `cli_integration` ingest round-trip assertions aligned with the recursive-chunker default
  (single chunk for the small fixture) and the relative source_ids from ADR-0007.

### Notes

- Set `LIBRARIAN_DAEMON=http://turbo:6700` on the host so `add`'s Gate 2 — and `query`/`health` —
  reach the daemon by default instead of `localhost:6700`.
- Known pre-existing issue (unrelated to this release): the `snapshot` integration test targets
  qdrant's gRPC port for a REST snapshot call; tracked separately.
