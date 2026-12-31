#!/usr/bin/env python3
"""列出程序用到的第三方代码和它们的许可证。用法：licenses.py <输出文件>"""

import json
import pathlib
import subprocess
import sys

NAMES = ("license", "licence", "copying", "notice", "unlicense", "copyright")

metadata = json.loads(
    subprocess.check_output(
        ["cargo", "metadata", "--locked", "--format-version", "1"]
        + ["--filter-platform", "aarch64-apple-darwin"]
    )
)
packages = {package["id"]: package for package in metadata["packages"]}
nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}

# 只算编进程序的，不算测试和构建时用到的。
used, waiting = set(), [metadata["resolve"]["root"]]
while waiting:
    package = waiting.pop()
    if package not in used:
        used.add(package)
        for other in nodes[package]["deps"]:
            if any(kind["kind"] is None for kind in other["dep_kinds"]):
                waiting.append(other["pkg"])

own = set(metadata["workspace_members"])
listed, texts = [], {}
for package in sorted((packages[id] for id in used - own), key=lambda p: p["name"]):
    name = f"{package['name']} {package['version']}"
    if not package["license"] and not package["license_file"]:
        sys.exit(f"{name} 没有写明许可证")
    source = package["repository"] or f"https://crates.io/crates/{package['name']}"
    listed.append(f"{name}\n  {package['license'] or package['license_file']}\n  {source}")
    if package["authors"]:
        listed[-1] += "\n  " + ", ".join(author.split(" <")[0] for author in package["authors"])
    folder = pathlib.Path(package["manifest_path"]).parent
    for file in sorted(folder.iterdir()):
        if file.is_file() and file.name.lower().startswith(NAMES):
            text = file.read_text(errors="replace").strip()
            texts.setdefault(text, []).append(name)

line = "\n\n" + "-" * 72 + "\n\n"
own_license = (
    "Snipeek is free software under the GNU General Public License, version 3, which is in the file\n"
    "LICENSE beside this one. Its source code is at https://github.com/kirklin/snipeek."
)
parts = [own_license]
parts += ["Snipeek uses the following open source software.\n\n" + "\n\n".join(listed)]
parts += [", ".join(names) + "\n\n" + text for text, names in texts.items()]
pathlib.Path(sys.argv[1]).write_text(line.join(parts) + "\n")
