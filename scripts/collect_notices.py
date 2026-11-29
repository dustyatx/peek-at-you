"""Reads `cargo metadata` JSON on stdin and prints the NOTICE files of every
crate compiled into the extension (normal dependencies only), each distinct
text once, followed by where to get the source of weak-copyleft components."""
import json
import os
import sys

meta = json.load(sys.stdin)
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
pkgs = {p["id"]: p for p in meta["packages"]}
root = meta["resolve"]["root"]

seen, stack = set(), [root]
while stack:
    pid = stack.pop()
    if pid in seen:
        continue
    seen.add(pid)
    for dep in nodes[pid]["deps"]:
        if any(k["kind"] is None for k in dep["dep_kinds"]):
            stack.append(dep["pkg"])

texts = {}  # notice text -> crate names
for pid in seen:
    p = pkgs[pid]
    if pid == root or p.get("source") is None:
        continue
    d = os.path.dirname(p["manifest_path"])
    for f in sorted(os.listdir(d)):
        if f.upper().startswith("NOTICE"):
            with open(os.path.join(d, f), encoding="utf-8", errors="replace") as fh:
                texts.setdefault(fh.read().strip(), []).append(f'{p["name"]} {p["version"]}')

mpl = sorted(f'{pkgs[i]["name"]} {pkgs[i]["version"]} ({pkgs[i].get("repository") or "crates.io"})'
             for i in seen if i != root and "MPL" in (pkgs[i].get("license") or ""))

out = ["Third-party notices for PeekAtYou", "=" * 33, ""]
out.append("NOTICE files of Apache-2.0 components (reproduced as Apache License 2.0, section 4(d), requires).")
out.append("")
for text, crates in sorted(texts.items(), key=lambda t: sorted(t[1])[0]):
    out.append("-" * 80)
    out.append("From: " + ", ".join(sorted(crates)))
    out.append("")
    out.append(text)
    out.append("")
out.append("-" * 80)
out.append("Source code of weak-copyleft components")
out.append("")
out.append("These components are used unmodified, under their own licenses (full texts in")
out.append("THIRD_PARTY_RUST.txt and THIRD_PARTY_JS.txt). Their source code is available at:")
out.append("")
for m in mpl:
    out.append(f"  MPL-2.0: {m}")
out.append("  EPL-2.0: elkjs, bundled inside mermaid.min.js (https://github.com/kieler/elkjs)")
print("\n".join(out))
