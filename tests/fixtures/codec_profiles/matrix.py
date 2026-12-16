#!/usr/bin/env python3
"""Qualify the public codec profiles on x86_64 Linux without a ROOT installation."""

import argparse
import hashlib
from itertools import combinations
import json
import os
from pathlib import Path
import re
import shlex
import subprocess
import tempfile
import tomllib

from verify import DIRECTORY, FIXTURE, MANIFEST, inventory

REPO = DIRECTORY.parents[2]
FIXTURES = DIRECTORY.parent
CONSUMER = FIXTURES / "custom_streamers" / "consumer"
TARGET = "x86_64-unknown-linux-gnu"
CODECS = ("zlib", "lz4", "zstd", "lzma")
BACKENDS = {
    "zlib": {
        "miniz_oxide": ("0.9.1", {"with-alloc", "simd", "simd-adler32"}),
        "adler2": ("2.0.1", set()),
        "simd-adler32": ("0.3.10", set()),
    },
    "libdeflate": {"libdeflate-sys": ("1.27.1", set())},
    "lz4": {"lz4_flex": ("0.14.0", {"safe-encode", "safe-decode", "checked-decode"})},
    "zstd": {"zstd-sys": ("2.1.1+zstd.1.5.7", {"std", "experimental", "vendored"})},
    "lzma": {"liblzma-sys": ("0.4.9", {"static"})},
}
NATIVE_BACKENDS = {
    "libdeflate-sys": ("static=deflate", "libdeflate_zlib_compress", "libdeflate_zlib_decompress_ex"),
    "zstd-sys": ("static=zstd", "ZSTD_versionNumber"),
    "liblzma-sys": ("static=lzma", "lzma_version_number"),
}
ENV = os.environ.copy()
ENV.pop("ZSTD_SYS_USE_PKG_CONFIG", None)


def command(*args, capture=False):
    return subprocess.run(args, cwd=REPO, env=ENV, check=True, text=True,
                          stdout=subprocess.PIPE if capture else None).stdout


def select_rustup_toolchain():
    selected = ENV.get("RUSTUP_TOOLCHAIN")
    if selected:
        # Rustup launches this Python script with an override, but standalone
        # Cargo and rustc binaries earlier on PATH do not honor that override.
        cargo_path = command("rustup", "which", "--toolchain", selected, "cargo", capture=True)
        bin_dir = Path(cargo_path.strip()).parent
        ENV["PATH"] = str(bin_dir) + os.pathsep + ENV.get("PATH", "")
        ENV["RUSTC"] = str(bin_dir / "rustc")
        ENV["RUSTDOC"] = str(bin_dir / "rustdoc")


def cargo(operation, manifest, *args, capture=False):
    return command("cargo", operation, "--locked", "--offline", "--manifest-path",
                   manifest, *args, capture=capture)


def feature_flags(features):
    flags = ["--no-default-features"]
    if features:
        flags.extend(("--features", ",".join(features)))
    return flags


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def graph(flags, codecs, default_edge):
    metadata = json.loads(cargo("metadata", CONSUMER / "Cargo.toml", "--format-version", "1",
                                "--filter-platform", TARGET, *flags, capture=True))
    packages = {package["id"]: package for package in metadata["packages"]}
    nodes = {packages[node["id"]]["name"]: node for node in metadata["resolve"]["nodes"]}
    assert len(nodes) == len(metadata["resolve"]["nodes"])
    assert "flate2" not in nodes
    assert set(nodes["froot"]["features"]) == codecs | ({"default"} if default_edge else set())
    if not codecs:
        assert set(nodes) == {"froot", "froot-custom-streamer-consumer", "xxhash-rust"}
    edge = "froot-consumer-default-edge"
    assert (edge in nodes) == default_edge
    if default_edge:
        consumer = nodes["froot-custom-streamer-consumer"]
        assert nodes["froot"]["id"] in consumer["dependencies"]
        assert nodes[edge]["id"] in consumer["dependencies"]
        assert nodes["froot"]["id"] in nodes[edge]["dependencies"]

    for codec, dependencies in BACKENDS.items():
        for name, (version, features) in dependencies.items():
            assert (name in nodes) == (codec in codecs), (codec, name, codecs)
            if name in nodes:
                assert packages[nodes[name]["id"]]["version"] == version
                assert set(nodes[name]["features"]) == features, (name, nodes[name]["features"])
    xxhash = nodes["xxhash-rust"]
    assert packages[xxhash["id"]]["version"] == "0.8.19"
    assert set(xxhash["features"]) == ({"xxh3", "xxh64"} if "lz4" in codecs else {"xxh3"})
    return {name: (packages[node["id"]], node["features"]) for name, node in nodes.items()}


def native_provenance(nodes):
    libraries = {}
    for name, version_prefix, patch, expected, header, license_file, license_id in (
        ("libdeflate-sys", "LIBDEFLATE", None, (1, 27), "libdeflate/libdeflate.h",
         "libdeflate/COPYING", "MIT"),
        ("zstd-sys", "ZSTD", "RELEASE", (1, 5, 7), "zstd/lib/zstd.h",
         "zstd/LICENSE", "BSD-3-Clause"),
        ("liblzma-sys", "LZMA", "PATCH", (5, 8, 4), "xz/src/liblzma/api/lzma/version.h",
         "xz/COPYING.0BSD", "0BSD"),
    ):
        source = Path(nodes[name][0]["manifest_path"]).parent
        definitions = dict(re.findall(r"^#define\s+(\w+)\s+(\d+)\s*$",
                                      (source / header).read_text(), re.MULTILINE))
        version = tuple(int(definitions[f"{version_prefix}_VERSION_{part}"])
                        for part in ("MAJOR", "MINOR", patch) if part)
        assert version == expected
        libraries[name] = {
            "version": ".".join(map(str, version)), "compiled_library_license": license_id,
            "source_documents_sha256": {file: sha256(source / file)
                                        for file in ("build.rs", header, license_file)},
        }
    return libraries


def native_toolchain():
    target_suffix = TARGET.replace("-", "_")
    cc_variables = [(f"{name}_{TARGET}", f"{name}_{target_suffix}", f"TARGET_{name}", name)
                    for name in ("CC", "AR", "CFLAGS", "ARFLAGS")]
    rust_linker = f"CARGO_TARGET_{target_suffix.upper()}_LINKER"
    variables = {key for group in cc_variables for key in group} | {
        rust_linker, "LD", "LDFLAGS", "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_BUILD_RUSTFLAGS", "LZMA_API_STATIC", "ZSTD_SYS_NO_HIDE_SYMBOLS",
        "NIX_CC", "NIX_CFLAGS_COMPILE", "NIX_LDFLAGS",
    }
    compiler, archiver = [next((ENV[key] for key in keys if ENV.get(key)), fallback)
                          for keys, fallback in zip(cc_variables, ("cc", "ar"))]
    tools = {"compiler": compiler, "archiver": archiver, "binutils_linker": ENV.get("LD", "ld")}
    if ENV.get(rust_linker):
        tools["rust_linker_override"] = ENV[rust_linker]
    return {
        "tools": {name: {"command": tool,
                         "version": command(*shlex.split(tool), "--version", capture=True).splitlines()[0]}
                  for name, tool in tools.items()},
        "build_environment": {key: ENV[key] for key in sorted(variables) if key in ENV},
        "cleared_environment": ["ZSTD_SYS_USE_PKG_CONFIG"],
    }


def external_tests(target_flags, flags, nodes):
    messages = cargo("test", CONSUMER / "Cargo.toml", *target_flags, *flags,
                     "--message-format=json", "--no-run", capture=True)
    tests = {}
    build_links = {}
    for line in messages.splitlines():
        message = json.loads(line)
        if message["reason"] == "compiler-artifact" and message["target"]["kind"] == ["test"]:
            tests[message["target"]["name"]] = message["executable"]
        if message["reason"] == "build-script-executed":
            build_links[message["package_id"]] = message["linked_libs"]
    for name in ("codec_profiles", "public_seams"):
        command(tests[name])

    binary = tests["codec_profiles"]
    dynamic = command("readelf", "-d", binary, capture=True)
    needed = re.findall(r"\(NEEDED\).*?\[([^]]+)\]", dynamic)
    assert not any(name.startswith(("libdeflate.", "libzstd.", "liblzma.")) for name in needed), needed
    nm = command("nm", "--defined-only", binary, capture=True)
    symbols = set(re.findall(r"^\w+ \w (\w+)$", nm, re.MULTILINE))
    native_links = {}
    native_symbols = []
    for package, (link, *required) in NATIVE_BACKENDS.items():
        for symbol in required:
            assert (symbol in symbols) == (package in nodes), (package, symbol)
        if package in nodes:
            linked = build_links[nodes[package][0]["id"]]
            assert link in linked, (package, linked)
            native_links[package] = linked
            native_symbols.extend(required)
    return {"native_version_symbols": sorted(native_symbols), "native_build_links": native_links,
            "dynamic_libraries": needed}


def repository_tests(target_flags, flags, target_dir):
    cargo("test", REPO / "Cargo.toml", *target_flags, *flags)
    cargo("build", REPO / "Cargo.toml", *target_flags, *flags, "--examples")
    examples = target_dir / TARGET / "debug" / "examples"
    with tempfile.TemporaryDirectory(prefix="froot-codec-examples-") as directory:
        destination = Path(directory)
        command(examples / "write_i32", destination / "scalar.root", "17", "events", "value", "flush")
        command(examples / "write_physics", destination / "physics.root", "tree", "p4", "9", "flush")
        command(examples / "write_conventional", FIXTURES / "conventional_records" / "records.root",
                destination / "conventional.root", "tree")
        command(examples / "write_clones", FIXTURES / "clones_sparse" / "sparse.root",
                destination / "clones.root", "tree", "p4s", "p4s", "9", "flush")
        outputs = list(destination.glob("*.root"))
        assert len(outputs) == 4 and all(path.stat().st_size > 0 for path in outputs)


def dependency_provenance(lock_path):
    lock = tomllib.loads(lock_path.read_text())["package"]
    checksums = {(item["name"], item["version"]): item["checksum"]
                 for item in lock if "checksum" in item}
    metadata = json.loads(cargo("metadata", CONSUMER / "Cargo.toml", "--format-version", "1",
                                "--features", "default-edge", capture=True))
    sources = {}
    for package in metadata["packages"]:
        if package["source"] is None:
            continue
        name, version = package["name"], package["version"]
        assert package["license"] or package["license_file"], name
        sources[f"{name}@{version}"] = {"license": package["license"],
                                       "license_file": package["license_file"],
                                       "registry": package["source"],
                                       "checksum": checksums[name, version]}
    return sources


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target-dir", type=Path, default=REPO / "target" / "codec-profiles")
    parser.add_argument("--report", type=Path, help="write the verified graph and provenance as JSON")
    parser.add_argument("--compile-only", action="store_true",
                        help="check all targets without executing tests or examples")
    args = parser.parse_args()
    if not __debug__:
        parser.error("the matrix requires Python assertions")
    if args.compile_only and args.report:
        parser.error("the qualification report requires the runtime matrix")
    select_rustup_toolchain()
    rustc = command("rustc", "-vV", capture=True).strip().splitlines()
    if f"host: {TARGET}" not in rustc:
        parser.error(f"the qualified matrix must run on {TARGET}")
    expected = json.loads(MANIFEST.read_text())
    assert inventory(FIXTURE.read_bytes(), expected["root_records"]) == expected
    target_dir = args.target_dir.resolve()
    target_flags = ("--target", TARGET, "--target-dir", target_dir)

    cases = {}
    profiles = []
    for count in range(len(CODECS) + 1):
        for features in combinations(CODECS, count):
            profiles.append(("+".join(features) or "none", feature_flags(features),
                             set(features), False, True))
            if "zlib" in features:
                accelerated = tuple("libdeflate" if f == "zlib" else f for f in features)
                profiles.append(("+".join(accelerated), feature_flags(accelerated),
                                 set(features) | {"libdeflate"}, False, True))
    profiles.extend((
        ("consumer-default", [], set(BACKENDS), False, False),
        ("unified-default-edge", feature_flags(("lz4", "default-edge")), set(BACKENDS), True, False),
    ))
    for name, flags, codecs, default_edge, check_repository in profiles:
        print(f"\n== {name} ==", flush=True)
        if args.compile_only:
            if check_repository:
                cargo("check", REPO / "Cargo.toml", *target_flags, *flags, "--all-targets")
            cargo("check", CONSUMER / "Cargo.toml", *target_flags, *flags, "--all-targets")
            continue
        nodes = graph(flags, codecs, default_edge)
        cases[name] = {"features": {name: features for name, (_, features) in nodes.items()},
                       **external_tests(target_flags, flags, nodes)}
        if check_repository:
            repository_tests(target_flags, flags, target_dir)

    if args.compile_only:
        print("Compiled 24 codec profiles, consumer defaults, and a unified default dependency edge.")
        return

    lock_path = CONSUMER / "Cargo.lock"
    report = {"target": TARGET, "rustc": rustc, "cargo": command("cargo", "--version", capture=True).strip(),
              "lockfiles_sha256": {"consumer": sha256(lock_path), "repository": sha256(REPO / "Cargo.lock")},
              "native_sources": native_provenance(nodes), "packages": dependency_provenance(lock_path),
              "native_toolchain": native_toolchain(),
              "repository_profiles": [name for name, _, _, _, enabled in profiles if enabled],
              "cases": cases}
    if args.report:
        args.report.write_text(json.dumps(report, indent=2, sort_keys=True) + "\n")
    print("Verified 24 codec profiles, consumer defaults, and a unified default dependency edge.")


if __name__ == "__main__":
    main()
