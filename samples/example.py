"""Example Python source for the code preview."""
from __future__ import annotations

import dataclasses
from pathlib import Path


@dataclasses.dataclass
class Job:
    name: str
    retries: int = 3

    def run(self, root: Path) -> bool:
        for attempt in range(self.retries):
            if (root / f"{self.name}.done").exists():
                return True
            print(f"attempt {attempt + 1} of {self.retries}")  # not yet
        return False


if __name__ == "__main__":
    ok = Job("train").run(Path("."))
    raise SystemExit(0 if ok else 1)
