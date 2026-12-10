"""Keep chapter links local and point to GitHub for supporting repository files."""

import json
import os
from pathlib import Path
import re
import subprocess
import sys
from urllib.parse import quote, unquote, urlsplit


MARKDOWN_LINK = re.compile(r"(?<=\]\()[^\s()]+(?=\))")


def chapters(items):
    for item in items:
        if "Chapter" in item:
            chapter = item["Chapter"]
            if chapter["source_path"] is not None:
                yield chapter
            yield from chapters(chapter["sub_items"])


def rewrite(content, source, chapter_paths, root, repository_at_revision):
    def resolve(match):
        link = match[0]
        parts = urlsplit(link)
        if parts.scheme or parts.netloc or not parts.path or parts.path.startswith("/"):
            return link

        suffix = link[len(parts.path):]
        target = (source.parent / unquote(parts.path)).resolve()
        if target in chapter_paths:
            # The index preprocessor gives README chapters an index.md path.
            relative = Path(os.path.relpath(chapter_paths[target], source.parent))
            return quote(relative.as_posix()) + suffix

        path = target.relative_to(root)
        return f"{repository_at_revision}/{quote(path.as_posix())}{suffix}"

    inside_code = False
    lines = []
    for line in content.splitlines(keepends=True):
        if line.lstrip().startswith("```"):
            inside_code = not inside_code
        lines.append(line if inside_code else MARKDOWN_LINK.sub(resolve, line))
    return "".join(lines)


def main():
    if sys.argv[1:2] == ["supports"]:
        return int(sys.argv[2] != "html")

    context, book = json.load(sys.stdin)
    root = Path(context["root"]).resolve()
    source_dir = root / context["config"]["book"]["src"]
    repository = context["config"]["output"]["html"]["git-repository-url"]
    head = subprocess.run(["git", "-C", str(root), "rev-parse", "HEAD"],
                          capture_output=True, text=True)
    revision = head.stdout.strip() if head.returncode == 0 else "development"
    repository_at_revision = f"{repository}/blob/{revision}"
    pages = [(source_dir / chapter["source_path"], chapter) for chapter in chapters(book["items"])]
    chapter_paths = {source.resolve(): source_dir / chapter["path"] for source, chapter in pages}
    for source, chapter in pages:
        chapter["content"] = rewrite(chapter["content"], source, chapter_paths, root, repository_at_revision)
    json.dump(book, sys.stdout)
    return 0


if __name__ == "__main__":
    sys.exit(main())
