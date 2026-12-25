#!/usr/bin/env python3
"""Writes THIRD-PARTY-LICENSES.txt: the licenses of everything built into the Mac and Linux programs.

Run it after changing or updating libraries. With --check it only tells whether the file
still matches the libraries in use. Needs Rust, for writing also its documentation (rust-docs).
"""
import glob, html, json, os, re, subprocess, sys

TARGETS = ["x86_64-unknown-linux-gnu", "aarch64-apple-darwin", "x86_64-apple-darwin"]
OUT = "THIRD-PARTY-LICENSES.txt"
NAME = re.compile(r"(licen[cs]e|copying|copyright|notice|unlicense|ofl|ufl)", re.I)
LINE = "=" * 78

MIT = """Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE."""


def run(*cmd):
    return subprocess.run(cmd, capture_output=True, text=True, check=True).stdout


def packages():
    used = set()
    for t in TARGETS:
        tree = run("cargo", "tree", "--locked", "-e", "normal,no-proc-macro", "--target", t, "--prefix", "none", "-f", "{p}")
        used |= {tuple(l.split()[:2]) for l in tree.splitlines() if l.strip()}
    meta = json.loads(run("cargo", "metadata", "--locked", "--format-version", "1"))
    found = [p for p in meta["packages"] if (p["name"], "v" + p["version"]) in used and p["name"] != "justcnc"]
    return sorted(found, key=lambda p: (p["name"], p["version"]))


def row(p):
    return f"{p['name']} {p['version']} | {p['license'] or 'see text'} | {p['repository'] or p['homepage'] or 'crates.io'}"


def files(p):
    root = os.path.dirname(p["manifest_path"])
    out = []
    for f in sorted(glob.glob(root + "/**/*", recursive=True)):
        inner = os.path.relpath(f, root)
        # Test data is not part of the program.
        if os.path.isfile(f) and NAME.match(os.path.basename(f)) and not f.endswith(".rs") and not inner.startswith("tests"):
            out.append(open(f, encoding="utf-8", errors="replace").read())
    return out


def rust():
    """The standard library's own notice, from the installed documentation."""
    root = os.path.join(run("rustc", "--print", "sysroot").strip(), "share/doc/rust")
    page = open(os.path.join(root, "COPYRIGHT-library.html"), encoding="utf-8").read()
    page = re.sub(r"(?s)<(style|script|head).*?</\1>", "", page)
    seen = set()

    def once(m):
        key = " ".join(html.unescape(m.group(2)).split())
        if key in seen:
            return "\n(Same text as further up in this notice.)\n"
        seen.add(key)
        return m.group(0)

    page = re.sub(r"(?s)<(pre)[^>]*>(.*?)</pre>", once, page)
    page = re.sub(r"(?i)<(br|/p|/h\d|/li|/div|/pre|/summary)[^>]*>", "\n", page)
    text = html.unescape(re.sub(r"<[^>]+>", "", page))
    return re.sub(r"\n[ \t]*(\n[ \t]*)+", "\n\n", text).strip()


def main():
    os.chdir(os.path.dirname(os.path.abspath(__file__)))
    all = packages()
    rows = [row(p) for p in all]
    if "--check" in sys.argv:
        text = open(OUT, encoding="utf-8").read()
        listed = [l for l in text.split(LINE)[1].splitlines() if " | " in l]
        if listed != rows:
            print("\n".join(sorted(set(listed) ^ set(rows))))
            sys.exit(f"{OUT} does not match the libraries in use. Run ./licenses.py.")
        print(f"{OUT} matches all {len(rows)} libraries.")
        return
    apache = next(t for p in all for t in files(p) if "Apache License" in t and "APPENDIX" in t)
    texts = {}  # the same text only once, whatever its line breaks
    for p in all:
        found = files(p)
        if not found:
            who = ", ".join(a.split("<")[0].strip() for a in p["authors"]) or f"the authors of {p['name']}"
            note = "(This library comes without a license file. This is the standard text of the license it states.)\n\n"
            if "MIT" in p["license"]:
                found = [f"{note}MIT License\n\nCopyright (c) {who}\n\n{MIT}"]
            elif "Apache-2.0" in p["license"]:
                found = [f"{note}Copyright {who}\n\n{apache}"]
            else:
                sys.exit(f"No license text for {p['name']}: {p['license']}")
        for t in found:
            key = " ".join(t.split())
            if key:
                texts.setdefault(key, (t.replace("\r\n", "\n").strip("\n"), []))[1].append(f"{p['name']} {p['version']}")
    parts = [
        "Licenses of the software built into justCNC\n\n"
        "justCNC itself is under the GNU General Public License, see LICENSE.\n"
        "It contains the libraries listed here, each under its own license. Some are only in the\n"
        "Mac or only in the Linux version. The license texts follow after the list.\n",
        "\n" + "\n".join(rows) + "\nand the Rust standard library, see the end\n",
    ]
    parts += [f"\nUsed by: {', '.join(dict.fromkeys(who))}\n\n{t}\n" for t, who in texts.values()]
    parts.append(f"\nUsed by: Rust standard library\n\n{rust()}\n")
    with open(OUT, "w", encoding="utf-8") as f:
        f.write((LINE + "\n").join(parts))
    print(f"{OUT}: {len(rows)} libraries, {len(texts)} different texts, {os.path.getsize(OUT) // 1024} KB")


main()
