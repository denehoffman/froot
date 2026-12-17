"""Record dependency versions and features for the TTree codec fixtures."""

from pathlib import Path
import subprocess

REPO = Path(__file__).resolve().parents[2]


def dependency_features(edges, feature=None):
    command = ["cargo", "tree", "--locked", "--color", "never", "--prefix", "none",
               "--format", "{p} [{f}]", "--edges", edges, "--no-default-features"]
    if feature:
        command.extend(["--features", feature])
    lines = subprocess.check_output(command, text=True, cwd=REPO).splitlines()
    # A release bump or a different checkout path does not change the codec profile.
    package, separator, features = lines[0].partition(f" ({REPO}) ")
    assert separator and package.startswith("froot v"), lines[0]
    lines[0] = f"froot {features}"
    return lines
