"""Writes the header that says how often the lamp blinks."""

from pathlib import Path

folder = Path("include")
folder.mkdir(exist_ok=True)
(folder / "blinks.h").write_text("#define BLINKS 3\n", encoding="utf-8")
