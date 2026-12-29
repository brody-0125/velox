#!/usr/bin/env python3
"""Construct an SPDX 2.3 document for one inspected, offline Velox AOT image."""
from email.parser import Parser
import hashlib
from pathlib import Path
import re
import tomllib
from urllib.parse import quote

from image_build import BINARIES, ROOTS, RUNTIME, canonical, sha

SHA256 = re.compile("[0-9a-f]{64}")
REVISION = re.compile("[0-9a-f]{40}")
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"
IMAGE = "SPDXRef-Image"


def installed(status):
    result = {}
    for block in status.decode().strip().split("\n\n"):
        paragraph = Parser().parsestr(block)
        if paragraph.defects or len(paragraph.get_all("Status", [])) != 1:
            raise ValueError("invalid dpkg status")
        if paragraph["Status"].split()[-1:] != ["installed"]:
            continue
        if any(len(paragraph.get_all(k, [])) != 1 for k in ("Package", "Version", "Architecture")):
            raise ValueError("incomplete dpkg package")
        name, version, arch = (paragraph[k] for k in ("Package", "Version", "Architecture"))
        if (not re.fullmatch(r"[a-z0-9][a-z0-9+.-]+", name)
                or not re.fullmatch(r"[A-Za-z0-9.+:~-]+", version)
                or not re.fullmatch(r"[a-z0-9-]+", arch) or (name, arch) in result):
            raise ValueError("invalid or duplicate installed package")
        result[name, arch] = version
    if not result:
        raise ValueError("empty OS inventory")
    return result


def validate_graphs(build, lock, files):
    if (build.get("schema") != 1 or build["profile"] != "release"
            or build["target"] != "x86_64-unknown-linux-gnu"
            or not build["rustc"].startswith("rustc 1.100.1 ")
            or set(build["graphs"]) != set(ROOTS) or build["lock_sha256"] != sha(lock)):
        raise ValueError("incorrect build profile, target, toolchain, roots or lock digest")
    locked = {}
    for p in tomllib.loads(lock.decode())["package"]:
        key = f'{p["name"]}@{p["version"]}'
        if key in locked:
            raise ValueError("ambiguous lock dependency")
        locked[key] = p
    entries, edges = {}, set()
    for root, graph in build["graphs"].items():
        if (set(graph["executables"]) != BINARIES[root]
                or graph["root"].split("@")[0] != root or graph["root"] not in graph["packages"]):
            raise ValueError("missing runtime executable or root")
        for name, digest in graph["executables"].items():
            if sha(files[f"/usr/local/bin/{name}"]) != digest:
                raise ValueError("binary digest differs from the compiler output")
        if root == RUNTIME and graph["packages"][graph["root"]]["features"] != ["aot"]:
            raise ValueError("expected AOT-only feature selection")
        reached = {graph["root"]}
        pairs = set()
        for parent, child in graph["edges"]:
            if parent not in graph["packages"] or child not in graph["packages"] or (parent, child) in pairs:
                raise ValueError("duplicate or dangling dependency edge")
            pairs.add((parent, child))
        while True:
            new = {b for a, b in pairs if a in reached} - reached
            if not new:
                break
            reached.update(new)
        if reached != set(graph["packages"]):
            raise ValueError("unreachable build dependency")
        edges.update(pairs)
        for key, item in graph["packages"].items():
            pkg = locked.get(key)
            if (not pkg or item["source"] != pkg.get("source", "workspace")
                    or item["source"] not in {"workspace", CRATES_IO}
                    or pkg["name"] in {"cranelift-codegen", "wasmtime-internal-cranelift"}):
                raise ValueError("invalid runtime package or source")
            if item["source"] == CRATES_IO and not SHA256.fullmatch(pkg.get("checksum", "")):
                raise ValueError("missing lock checksum")
            entries[key] = pkg
    return entries, sorted(edges)


def checksum(digest, algorithm="SHA256"):
    return {"algorithm": algorithm, "checksumValue": digest}


def package(ref, name, version, purl=None):
    p = {"SPDXID": ref, "name": name, "versionInfo": version, "downloadLocation": "NOASSERTION",
         "filesAnalyzed": False, "licenseConcluded": "NOASSERTION",
         "licenseDeclared": "NOASSERTION", "copyrightText": "NOASSERTION"}
    if purl:
        p["externalRefs"] = [{"referenceCategory": "PACKAGE-MANAGER", "referenceType": "purl",
                              "referenceLocator": purl}]
    return p


def component_id(kind, key):
    return "SPDXRef-" + kind + "-" + sha(key.encode())


def document(image_id, revision, created, build, lock, status, files):
    if not SHA256.fullmatch(image_id) or not REVISION.fullmatch(revision):
        raise ValueError("expected exact image and revision")
    crates, edges = validate_graphs(build, lock, files)
    debs = installed(status)
    image = package(IMAGE, "velox-offline-aot-linux-amd64", revision)
    image["checksums"] = [checksum(image_id)]
    image["comment"] = "SHA256 is the immutable local Docker image ID reported by image inspect. Offline replay only."
    doc = {
        "spdxVersion": "SPDX-2.3", "dataLicense": "CC0-1.0", "SPDXID": "SPDXRef-DOCUMENT",
        "name": f"velox-runtime-{revision}", "documentNamespace": f"https://spdx.org/spdxdocs/velox-{image_id}",
        "creationInfo": {"created": created, "creators": ["Tool: velox-image-evidence-1"]},
        "documentDescribes": [IMAGE], "packages": [image], "files": [], "relationships": [],
        "comment": ("Normal target libraries observed in release compiler artifacts, installed Debian packages "
                    "and selected runtime files. Build tools, proc macros, and individual system files are out of scope. "
                    "Compiler artifacts do not prove that all library code survived link-time optimization."),
    }

    def relate(left, kind, right):
        doc["relationships"].append({"spdxElementId": left, "relationshipType": kind,
                                     "relatedSpdxElement": right})

    for key, dep in sorted(crates.items()):
        name, version = dep["name"], dep["version"]
        ref = component_id("Cargo", key)
        registry = "source" in dep
        p = package(ref, name, version, f"pkg:cargo/{name}@{quote(version)}" if registry else None)
        if registry:
            p["downloadLocation"] = f"https://crates.io/api/v1/crates/{name}/{version}/download"
            p["checksums"] = [checksum(dep["checksum"])]
        else:
            p["comment"] = "Workspace component at Git revision " + revision
        doc["packages"].append(p)
        relate(IMAGE, "CONTAINS", ref)
    for left, right in edges:
        relate(component_id("Cargo", left), "DEPENDS_ON", component_id("Cargo", right))
    for (name, arch), version in sorted(debs.items()):
        ref = component_id("Deb", f"{name}:{arch}")
        purl = f"pkg:deb/debian/{quote(name)}@{quote(version)}?arch={arch}&distro=bookworm"
        doc["packages"].append(package(ref, name, version, purl))
        relate(IMAGE, "CONTAINS", ref)
    for path, data in sorted(files.items()):
        ref = component_id("File", path)
        doc["files"].append({
            "fileName": "." + path, "SPDXID": ref, "licenseConcluded": "NOASSERTION",
            "copyrightText": "NOASSERTION", "licenseInfoInFiles": ["NOASSERTION"],
            "checksums": [checksum(hashlib.sha1(data, usedforsecurity=False).hexdigest(), "SHA1"),
                          checksum(sha(data))],
        })
        relate(IMAGE, "CONTAINS", ref)
        for graph in build["graphs"].values():
            if Path(path).name in graph["executables"]:
                relate(ref, "DEPENDS_ON", component_id("Cargo", graph["root"]))
    counts = {"cargo": len(crates), "deb": len(debs), "files": len(files), "edges": len(edges)}
    return canonical(doc), counts
