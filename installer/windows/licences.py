#!/usr/bin/env python3
"""licences.py TARGET...: the licences of every library inside the program for these targets of Rust,
on the standard output."""
import json, pathlib, subprocess, sys

targets = sys.argv[1:]
meta = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--format-version", "1", "--locked"] + [a for t in targets for a in ("--filter-platform", t)]))
packages = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
own = set(meta["workspace_members"])

# What is linked: not the tools of the tests and of the build.
seen, queue = set(), list(own)
while queue:
    at = queue.pop()
    if at in seen:
        continue
    seen.add(at)
    queue += [d["pkg"] for d in nodes[at]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]

print("LibreConta contine biblioteci cu licentele de mai jos. / LibreConta contains libraries under these licences.")
print("SQLite (https://sqlite.org) is in the public domain.")
print("Selawik (https://github.com/microsoft/Selawik), literele ecranelor / the letters of the screens:")
print(pathlib.Path("crates/server/ui/fonts/LICENSE.txt").read_text(encoding="utf-8").strip())
if any("windows" in target for target in targets):
    print("\nWebView2Loader.dll (https://aka.ms/webview): Copyright (C) Microsoft Corporation. All rights reserved.")
    print(pathlib.Path("installer/windows/WebView2-LICENSE.txt").read_text(encoding="utf-8").strip())
missing = []
for package in sorted((packages[i] for i in seen - own), key=lambda p: (p["name"], p["version"])):
    folder = pathlib.Path(package["manifest_path"]).parent
    texts = sorted(f for f in folder.iterdir()
                   if f.is_file() and f.name.upper().startswith(("LICEN", "COPYING", "NOTICE", "COPYRIGHT", "UNLICENSE")))
    print("\n" + "=" * 100)
    print(f'{package["name"]} {package["version"]}: {package["license"] or "see below"}, {package["repository"] or ""}')
    if not texts:
        missing.append(f'{package["name"]} ({package["license"]})')
        print("Authors: " + ", ".join(package["authors"]))
    for text in texts:
        print("-" * 100 + f"\n{text.name}\n")
        print(text.read_text(encoding="utf-8", errors="replace").strip())
print(f"{len(seen - own)} libraries, without a licence text: {', '.join(missing) or 'none'}", file=sys.stderr)
