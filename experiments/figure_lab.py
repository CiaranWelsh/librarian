"""Measure what the literature recommends on the same searches as the 57% result.

Arms, each over the whole collection and over figures only, with no parameter tuned on these
queries: dense (today's search), BM25, reciprocal rank fusion of the two (k=60), and that fusion
reranked by a cross-encoder. Prints top-1, top-5, top-10, top-20 and MRR per query style.

Usage: python figure_lab.py fuse      read the corpus, run the first three arms, save candidates
       python figure_lab.py rerank    rerank the saved candidates and score them
Reads OPENAI_API_KEY from the environment; never prints it. Reads Qdrant and the store only.
"""
import collections
import hashlib
import json
import math
import os
import re
import sqlite3
import sys
import urllib.request

QDRANT = "http://localhost:6333/collections/software"
MODEL, DIMENSIONS = "text-embedding-3-large", 3072
DEPTH = 150
RERANK_DEPTH = 100
RRF_K = 60
BM25_K1, BM25_B = 1.2, 0.75
RERANKER = "BAAI/bge-reranker-v2-m3"
LAB = "/data/figures-scratch/retrieval-lab"
QUERIES = os.path.join(os.path.dirname(os.path.abspath(__file__)), "figure-searches.jsonl")
SCOPES = ("all", "figures")


def post(url, body, headers=None):
    request = urllib.request.Request(
        url, json.dumps(body).encode(), {"Content-Type": "application/json", **(headers or {})}
    )
    with urllib.request.urlopen(request, timeout=300) as response:
        return json.load(response)


def searches():
    """One row per search: its style, its text and the key of the figure it should find."""
    store = sqlite3.connect("file:/data/corpus/software/figures.sqlite?mode=ro", uri=True)
    numbers = {}
    for resource, number, image in store.execute("select resource, number, image from figure"):
        numbers.setdefault((resource, hashlib.sha256(image).hexdigest()), number)
    rows = []
    for line in open(QUERIES):
        row = json.loads(line)
        number = numbers.get((row["resource"], row["sha"]))
        if number is not None:
            target = f"software/figures/{row['resource']}#{number}"
            rows += [{"style": row["style"], "query": q, "target": target} for q in row["queries"]]
    return rows


def corpus():
    """Every chunk's key and text, without vectors, read once and kept on disk."""
    path = f"{LAB}/corpus.jsonl"
    if not os.path.exists(path):
        with open(path, "w") as out:
            offset = None
            while True:
                body = {"limit": 2000, "with_payload": ["source_id", "chunk_index", "text"], "with_vector": False}
                if offset is not None:
                    body["offset"] = offset
                result = post(f"{QDRANT}/points/scroll", body)["result"]
                for point in result["points"]:
                    p = point["payload"]
                    out.write(json.dumps({"key": f"{p['source_id']}#{p['chunk_index']}", "text": p.get("text", "")}) + "\n")
                offset = result.get("next_page_offset")
                if offset is None:
                    break
    return [json.loads(line) for line in open(path)]


def is_figure(key):
    return key.startswith("software/figures/")


class Bm25:
    TOKEN = re.compile(r"[a-z0-9]+")

    def __init__(self, documents):
        self.keys = [d["key"] for d in documents]
        self.postings = collections.defaultdict(list)
        self.lengths = []
        for index, document in enumerate(documents):
            counts = collections.Counter(self.TOKEN.findall(document["text"].lower()))
            self.lengths.append(sum(counts.values()))
            for term, count in counts.items():
                self.postings[term].append((index, count))
        self.mean_length = sum(self.lengths) / len(self.lengths)

    def top(self, query, depth, keep):
        scores = collections.defaultdict(float)
        for term in set(self.TOKEN.findall(query.lower())):
            posting = self.postings.get(term, [])
            if not posting:
                continue
            idf = math.log(1 + (len(self.keys) - len(posting) + 0.5) / (len(posting) + 0.5))
            for index, count in posting:
                norm = 1 - BM25_B + BM25_B * self.lengths[index] / self.mean_length
                scores[index] += idf * count * (BM25_K1 + 1) / (count + BM25_K1 * norm)
        ranked = sorted(scores, key=scores.get, reverse=True)
        return [self.keys[i] for i in ranked if keep(self.keys[i])][:depth]


def embed(texts):
    vectors = []
    for start in range(0, len(texts), 256):
        reply = post(
            "https://api.openai.com/v1/embeddings",
            {"model": MODEL, "dimensions": DIMENSIONS, "input": texts[start:start + 256]},
            {"Authorization": f"Bearer {os.environ['OPENAI_API_KEY']}"},
        )
        vectors += [item["embedding"] for item in reply["data"]]
    return vectors


def dense(vector, scope):
    body = {"vector": {"name": "text", "vector": vector}, "limit": DEPTH,
            "with_payload": ["source_id", "chunk_index"], "with_vector": False}
    if scope == "figures":
        body["filter"] = {"must": [{"key": "content_type", "match": {"value": "figure"}}]}
    points = post(f"{QDRANT}/points/search", body)["result"]
    return [f"{p['payload']['source_id']}#{p['payload']['chunk_index']}" for p in points]


def fuse(*rankings):
    scores = collections.defaultdict(float)
    for ranking in rankings:
        for rank, key in enumerate(ranking):
            scores[key] += 1 / (RRF_K + rank + 1)
    return sorted(scores, key=scores.get, reverse=True)


def report(arm, rows, rankings):
    by_style = collections.defaultdict(list)
    for row, ranking in zip(rows, rankings):
        rank = ranking.index(row["target"]) + 1 if row["target"] in ranking else None
        by_style[row["style"]].append(rank)
    for style, ranks in sorted(by_style.items()):
        n = len(ranks)
        share = lambda k: sum(1 for r in ranks if r and r <= k) / n
        mrr = sum(1 / r for r in ranks if r) / n
        print(f"{arm:24} {style:9} n={n} top1={share(1):4.0%} top5={share(5):4.0%} "
              f"top10={share(10):4.0%} top20={share(20):4.0%} MRR={mrr:.2f}", flush=True)


def run_fusion():
    rows = searches()
    documents = corpus()
    print(f"{len(rows)} searches over {len(documents)} chunks, "
          f"{sum(is_figure(d['key']) for d in documents)} of them figures", flush=True)
    index = Bm25(documents)
    vectors = embed([row["query"] for row in rows])
    candidates = {}
    for scope in SCOPES:
        keep = is_figure if scope == "figures" else (lambda key: True)
        by_dense = [dense(vector, scope) for vector in vectors]
        by_bm25 = [index.top(row["query"], DEPTH, keep) for row in rows]
        fused = [fuse(d, b) for d, b in zip(by_dense, by_bm25)]
        report(f"{scope} dense", rows, by_dense)
        report(f"{scope} bm25", rows, by_bm25)
        report(f"{scope} dense+bm25", rows, fused)
        candidates[scope] = fused
    json.dump({"rows": rows, "candidates": candidates}, open(f"{LAB}/candidates.json", "w"))


def run_rerank():
    import torch
    from transformers import AutoModelForSequenceClassification, AutoTokenizer

    saved = json.load(open(f"{LAB}/candidates.json"))
    rows, candidates = saved["rows"], saved["candidates"]
    text_of = {d["key"]: d["text"] for d in corpus()}
    tokenizer = AutoTokenizer.from_pretrained(RERANKER)
    model = AutoModelForSequenceClassification.from_pretrained(RERANKER, use_safetensors=True).eval()
    torch.set_num_threads(int(os.environ.get("LAB_THREADS", "8")))
    cache = {}

    def scores_of(query, keys):
        missing = [k for k in keys if (query, k) not in cache]
        for start in range(0, len(missing), 16):
            batch = missing[start:start + 16]
            encoded = tokenizer([[query, text_of[k]] for k in batch], padding=True, truncation=True,
                                max_length=512, return_tensors="pt")
            with torch.no_grad():
                logits = model(**encoded).logits.view(-1).tolist()
            cache.update({(query, k): s for k, s in zip(batch, logits)})
        return [cache[(query, k)] for k in keys]

    for scope in reversed(SCOPES):
        reranked = []
        for position, (row, fused) in enumerate(zip(rows, candidates[scope])):
            top = fused[:RERANK_DEPTH]
            scored = sorted(zip(scores_of(row["query"], top), top), key=lambda pair: pair[0], reverse=True)
            reranked.append([key for _, key in scored] + fused[RERANK_DEPTH:])
            if position % 10 == 9:
                print(f"{scope} reranked {position + 1}/{len(rows)}", flush=True)
        report(f"{scope} dense+bm25+rerank", rows, reranked)


if __name__ == "__main__":
    os.makedirs(LAB, exist_ok=True)
    {"fuse": run_fusion, "rerank": run_rerank}[sys.argv[1]]()
