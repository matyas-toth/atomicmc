"""Locate the (gitignored) `.research` directory, also from linked git worktrees."""

import os

_ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))


def find(root: str = _ROOT) -> str:
    env = os.environ.get("ATOMIC_RESEARCH_DIR")
    if env:
        return env
    local = os.path.join(root, ".research")
    if os.path.isdir(local):
        return local
    # linked worktree: `.git` is a file "gitdir: <main>/.git/worktrees/<name>"
    dot = os.path.join(root, ".git")
    if os.path.isfile(dot):
        gitdir = open(dot, encoding="utf-8").read().split(":", 1)[1].strip()
        main = os.path.dirname(os.path.dirname(os.path.dirname(gitdir)))
        return os.path.join(main, ".research")
    return local


RESEARCH = find()
