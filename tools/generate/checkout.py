import os
import subprocess
from pathlib import Path


def tmuxspec(repo_root: Path) -> Path:
    env_path = os.environ.get("MUX_TMUXSPEC")
    if env_path:
        return Path(env_path)
    sibling = repo_root.parent / "tmuxspec"
    if sibling.is_dir():
        return sibling
    done = subprocess.run(
        ["git", "-C", str(repo_root), "rev-parse", "--path-format=absolute", "--git-common-dir"],
        capture_output=True,
        text=True,
    )
    if done.returncode == 0 and done.stdout.strip():
        return Path(done.stdout.strip()).parent.parent / "tmuxspec"
    return sibling
