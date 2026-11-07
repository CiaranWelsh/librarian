# Finding figures by text search

*2026-11-06. The literature, then a measurement on the `software` collection. The script and
searches are `experiments/figure_lab.py` and `experiments/figure-searches.jsonl`.*

An agent that wants a figure searches with words, because each figure is one chunk holding its
caption and a description Sonnet wrote from the image. In `software` those 14,168 figure chunks
sit among 159,504 text chunks, and a plain search has to beat all of them. It put the right figure
in the top five for 57% of short searches and 88% of detailed ones (86% through the daemon, one
search apart).

That left two questions, whether written descriptions are the wrong way to represent a figure and
whether a better search method would close the gap. The literature supports the descriptions and
points to keyword search and reranking as the method, so both were measured on the same searches.

The largest gain came from neither. Searching the figures alone puts the right figure in the top
five for 84% of short searches and 98% of detailed ones, with no new data, model or spending.
`librarian query --figures` does this through a filter the daemon and the index already had.
Keyword search and reranking add nothing measurable on top of it, so neither is built.

## What the literature reports

Written descriptions retrieve about as well as image embeddings. Within a single document, GPT-4o
descriptions indexed with ColBERT reach a recall at five of 54.4 and ColPali's image embeddings
54.0, against about 33 for the best OCR text (MMDocIR, arXiv 2501.08828). On 40 questions about
one company's earnings calls, GPT-5 summaries reach a recall at five of 0.536 and Jina v4 image
embeddings 0.553, though the image embeddings rank better, with a mean average precision of 0.523
against 0.396 (Lumer et al., arXiv 2511.16654). Summaries also slightly beat CLIP in Riedler and
Langer (arXiv 2410.21943), who report no retrieval metrics.

The published gains come from combining methods. On text, adding contextual embeddings, BM25 and a
reranker over 150 candidates lowers the failure rate at twenty from 5.7% to 3.7%, 2.9% and 1.9% in
turn (Anthropic, Contextual Retrieval). On documents with images, fusing a text retriever with an
image retriever raises recall at ten from .829 and .843 to .914 in one domain (UniDoc-Bench, arXiv
2510.03663). These pools and questions differ from ours, so the numbers give a direction and not a
target.

## What was measured

Opus wrote two short and two detailed searches for each of 29 figures from the image alone, 116 in
all, each with one right answer. Every method ran on those searches with no parameter tuned on
them. Dense is the librarian's embedding search. BM25 is keyword search (k1 1.2, b 0.75) over the
chunk text. Dense + BM25 merges the two lists by reciprocal rank fusion (k 60), which scores a
chunk by its rank in each list. Rerank then has a cross-encoder, BAAI/bge-reranker-v2-m3, read each
search with each of the merged top 100 and reorder them. MRR is mean reciprocal rank, which scores
a first place 1, a second place 0.5 and so on.

Short searches, 58 of them:

| Searched         | Method                | Top 1 | Top 5 | Top 10 | Top 20 | MRR  |
|------------------|-----------------------|-------|-------|--------|--------|------|
| whole collection | dense                 | 28%   | 57%   | 71%    | 81%    | 0.42 |
| whole collection | BM25                  | 33%   | 71%   | 78%    | 84%    | 0.49 |
| whole collection | dense + BM25          | 36%   | 74%   | 78%    | 90%    | 0.51 |
| whole collection | dense + BM25 + rerank | 47%   | 76%   | 88%    | 93%    | 0.59 |
| figures only     | dense                 | 45%   | 84%   | 93%    | 98%    | 0.61 |
| figures only     | BM25                  | 50%   | 76%   | 91%    | 97%    | 0.63 |
| figures only     | dense + BM25          | 48%   | 83%   | 91%    | 98%    | 0.64 |
| figures only     | dense + BM25 + rerank | 59%   | 81%   | 98%    | 100%   | 0.71 |

Detailed searches, 58 of them:

| Searched         | Method                | Top 1 | Top 5 | Top 10 | Top 20 | MRR  |
|------------------|-----------------------|-------|-------|--------|--------|------|
| whole collection | dense                 | 57%   | 88%   | 97%    | 98%    | 0.70 |
| whole collection | BM25                  | 71%   | 95%   | 100%   | 100%   | 0.81 |
| whole collection | dense + BM25          | 60%   | 97%   | 100%   | 100%   | 0.76 |
| whole collection | dense + BM25 + rerank | 67%   | 93%   | 100%   | 100%   | 0.80 |
| figures only     | dense                 | 67%   | 98%   | 100%   | 100%   | 0.80 |
| figures only     | BM25                  | 76%   | 95%   | 100%   | 100%   | 0.84 |
| figures only     | dense + BM25          | 72%   | 100%  | 100%   | 100%   | 0.84 |
| figures only     | dense + BM25 + rerank | 72%   | 93%   | 100%   | 100%   | 0.83 |

One search is 1.7 points, and the 95% interval around 84% is about nine points either side, so a
gap of a few points is noise.

Searching figures alone brings 16 more of the 58 short searches into the top five, and it can't
hurt, because removing competitors never lowers a figure's rank. Keyword search helps most when
figures compete with the whole collection, where it lifts short searches from 57% to 74%. Within
figures the merged list stays within one search of dense alone.

Reranking lifts the right figure to first place more often and into the top ten, from 45% to 59%
and from 93% to 98% on short searches. Its top five falls, though, from 84% to 81% on short
searches and from 98% to 93% on detailed ones. It took 105 minutes for 232 searches on a busy
processor, about 27 seconds each against 0.27 for a figures-only search. A graphics card would be
faster, but Marker held turbo's during this run, so that wasn't measured.

The same 116 searches through the real CLI and daemon gave the dense figures-only row exactly, with
no text chunk among the hits. They also gave the top eight, the limit the `cw:librarian` skill
tells agents to use, at 90% of short searches and 100% of detailed ones.

## What the misses were

Nine short searches missed the top five, and in eight of them the hits above the right figure show
the same subject. "How does Command pattern decouple invoker from receiver?" wanted the diner
analogy in Head First Design Patterns and got the Gang of Four's class diagram of the pattern first,
which answers it at least as well. These count as misses only because each search has one right
answer, so 84% understates what an agent gets. This comes from reading the top three hits'
descriptions, not from a blind judgement.

The ninth is a real failure. "How can independent contributors build one coherent whole?" wanted a
photograph of the AIDS Memorial Quilt and never reached the top 20. The search is abstract and the
chunk mostly describes a quilt.

## Limits

All 29 figures come from four works, and Opus wrote the searches rather than an agent doing real
work. Opus and Sonnet also looked at the same images, so they share vocabulary, which flatters BM25
and may flatter dense search too.

The option only helps when the agent asks for it. A plain search stays at 57%, so the agent has to
know it wants a figure and add `--figures`.

## What this decides

Build `--figures` and keep the descriptions. Don't build a BM25 index, a reranker or image
embeddings for figures. Hybrid search stays an open question for text search, where the
whole-collection rows suggest it could help, and it needs its own test against the golden probes
because it means a sparse vector on every point of every collection.
