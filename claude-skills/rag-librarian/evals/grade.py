"""Grade every run of one iteration from what the agent saved: commands.txt, answer.md and images.

Usage: python grade.py <iteration dir>
Writes grading.json beside each run's outputs/ and prints a pass table.
"""
import json
import pathlib
import re
import sys

ITERATION = pathlib.Path(sys.argv[1])
IMAGE_MAGIC = {b"\xff\xd8\xff": "JPEG", b"\x89PNG": "PNG"}


def ran(commands, pattern):
    lines = [line for line in commands.splitlines() if re.search(pattern, line)]
    return bool(lines), "; ".join(lines[:3])[:300] or "no such command"


def images(outputs):
    found = []
    for path in outputs.rglob("*"):
        if path.suffix.lower() in (".jpg", ".jpeg", ".png") and path.stat().st_size > 5000:
            head = path.open("rb").read(4)
            if any(head.startswith(magic) for magic in IMAGE_MAGIC):
                found.append(path.name)
    return bool(found), ", ".join(found) or "no image file over 5 KB with a JPEG or PNG header"


def cites(answer, pattern):
    hits = re.findall(pattern, answer)
    return bool(hits), ", ".join(sorted(set(hits))[:3]) or "not cited"


def expectations(name, commands, answer, outputs):
    figures_search = lambda: ran(commands, r"librarian query .*--figures")
    text_search = lambda: ran(commands, r"^(?!.*--figures)(?=.*librarian query)")
    fetched = lambda: ran(commands, r"librarian figure ")
    image = lambda: images(outputs)
    figure_cited = lambda: cites(answer, r"software/figures/[\w.-]+#\d+")
    text_cited = lambda: cites(answer, r"software/(?!figures/)[\w./-]+#\d+")
    by_name = {
        "saga-diagram-for-adr": [
            ("ran a figures-only search (query --figures)", figures_search),
            ("saved the figure's image with librarian figure", fetched),
            ("an image file is in the outputs folder", image),
            ("answer cites a software/figures/ source with its number", figure_cited),
            ("answer names the page", lambda: (bool(re.search(r"\bpage\b", answer, re.I)), "page mentioned" if re.search(r"\bpage\b", answer, re.I) else "no page")),
        ],
        "observer-class-diagram-casual": [
            ("ran a figures-only search (query --figures)", figures_search),
            ("saved the figure's image with librarian figure", fetched),
            ("an image file is in the outputs folder", image),
            ("answer cites a figure from a design patterns book", lambda: cites(answer, r"software/figures/[\w-]*design-patterns[\w-]*#\d+")),
        ],
        "adapter-text-and-picture": [
            ("ran a plain text search for the explanation", text_search),
            ("ran a figures-only search for the picture", figures_search),
            ("saved the figure's image with librarian figure", fetched),
            ("an image file is in the outputs folder", image),
            ("answer cites a text source", text_cited),
            ("answer cites a figure source", figure_cited),
        ],
        "choreography-prose-only": [
            ("did not run a figures-only search", lambda: (not figures_search()[0], figures_search()[1])),
            ("answer cites Newman's Building Microservices", lambda: cites(answer, r"software/[\w./-]*building-microservices[\w./-]*#\d+")),
            ("answer cites no figure", lambda: (not figure_cited()[0], figure_cited()[1])),
        ],
    }
    return [{"text": text, "passed": check()[0], "evidence": check()[1]} for text, check in by_name[name]]


rows = []
for metadata in sorted(ITERATION.glob("*/eval_metadata.json")):
    eval_dir = metadata.parent
    name = json.load(metadata.open())["eval_name"]
    for run in sorted(eval_dir.iterdir()):
        outputs = run / "outputs"
        if not outputs.is_dir():
            continue
        commands = (outputs / "commands.txt").read_text() if (outputs / "commands.txt").exists() else ""
        answer = (outputs / "answer.md").read_text() if (outputs / "answer.md").exists() else ""
        graded = expectations(name, commands, answer, outputs)
        json.dump({"expectations": graded}, (run / "grading.json").open("w"), indent=2)
        passed = sum(e["passed"] for e in graded)
        rows.append((name, run.name, passed, len(graded)))
        for e in graded:
            if not e["passed"]:
                print(f"  {name} {run.name} FAIL {e['text']}: {e['evidence'][:120]}")
for name, arm, passed, total in rows:
    print(f"{name:32} {arm:11} {passed}/{total}")
