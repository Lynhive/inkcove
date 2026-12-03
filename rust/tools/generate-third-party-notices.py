#!/usr/bin/env python3
"""Generate THIRD_PARTY_LICENSES.txt from Cargo workspace metadata.

Zero external dependencies: relies only on Python stdlib + `cargo metadata`.
Run from any directory:
    python open-source/rust/tools/generate-third-party-notices.py
"""
from __future__ import annotations

import json
import subprocess
import sys
from collections import Counter
from pathlib import Path

RUST_DIR = Path(__file__).resolve().parents[1]
MANIFEST = RUST_DIR / "Cargo.toml"
OUTPUT = RUST_DIR / "crates" / "mochi-app" / "assets" / "licenses" / "THIRD_PARTY_LICENSES.txt"
VENDOR_DIR = RUST_DIR / "vendor"


def main() -> int:
    proc = subprocess.run(
        ["cargo", "metadata", "--locked", "--manifest-path", str(MANIFEST), "--format-version", "1"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        check=False,
    )
    if proc.returncode != 0:
        sys.stderr.write(proc.stderr)
        return proc.returncode

    data = json.loads(proc.stdout)
    workspace_ids = set(data.get("workspace_members", []))

    seen: dict[tuple[str, str], dict] = {}
    for pkg in data.get("packages", []):
        if pkg["id"] in workspace_ids and VENDOR_DIR not in Path(pkg["manifest_path"]).resolve().parents:
            continue
        key = (pkg["name"], pkg["version"])
        seen[key] = pkg

    pkgs = [seen[k] for k in sorted(seen.keys(), key=lambda item: (item[0].lower(), item[1]))]
    dist = Counter()
    mpl_crates = []
    for pkg in pkgs:
        lic = pkg.get("license") or f"See license file ({pkg.get('license_file') or 'unspecified'})"
        dist[lic] += 1
        if "MPL-" in lic.upper():
            mpl_crates.append((pkg["name"], pkg["version"], lic, pkg.get("repository") or pkg.get("homepage") or "https://crates.io/crates/" + pkg["name"]))

    lines: list[str] = [
        "Inkcove — Third-Party Rust Crate Notices",
        "===============================================",
        "",
        "Inkcove is licensed under the MIT License (see LICENSE in the repository root).",
        "Binary distributions statically link the third-party Rust crates listed below.",
        "Additional bundled font, icon, and runtime notices live alongside this file in `licenses/`.",
        "",
        f"Total external crates: {len(pkgs)}",
        "",
        "License Summary",
        "---------------",
    ]
    for lic, count in sorted(dist.items(), key=lambda kv: (-kv[1], kv[0])):
        lines.append(f"  {count:4d}  {lic}")

    if mpl_crates:
        lines += [
            "",
            "Weak-Copyleft (MPL-2.0) Source Availability Notice",
            "--------------------------------------------------",
            "The following crates are used unmodified under the Mozilla Public License 2.0 (MPL-2.0).",
            "Their complete source code is available from crates.io and their upstream repositories:",
            "",
        ]
        for name, version, lic, repo in mpl_crates:
            lines.append(f"  - {name} {version} ({lic}) — {repo}")

    lines += [
        "",
        "Complete External Crate Inventory",
        "---------------------------------",
    ]
    for pkg in pkgs:
        name = pkg["name"]
        version = pkg["version"]
        lic = pkg.get("license") or f"See {pkg.get('license_file') or 'upstream'}"
        url = pkg.get("repository") or pkg.get("homepage") or f"https://crates.io/crates/{name}"
        lines.append(f"- {name} {version} | {lic} | {url}")

    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"Wrote {OUTPUT} ({len(pkgs)} crates, {len(mpl_crates)} MPL-2.0 notices).")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
