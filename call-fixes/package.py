"""Pack one WASM and its two independently built native companions."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
from urllib.parse import urlsplit


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--macos-arm64", type=Path, required=True)
    parser.add_argument("--windows-x64", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--base-url", default="https://localhost",
                        help="HTTPS download directory. The default is for cache-only local testing.")
    parser.add_argument("--plugin-pack", default="plugin-pack")
    args = parser.parse_args()
    url = urlsplit(args.base_url)
    if url.scheme != "https" or not url.hostname or url.query or url.fragment:
        parser.error("--base-url must be an HTTPS directory URL")

    env = os.environ.copy()
    args.out.mkdir(parents=True, exist_ok=True)
    for platform, source, name, architecture in (
        ("MACOS_ARM64", args.macos_arm64, "call-fixes-macos-arm64.dylib", "arm64"),
        ("WINDOWS_X64", args.windows_x64, "call-fixes-windows-x64.dll", "x86-64"),
    ):
        description = subprocess.check_output(["file", "-b", source], text=True)
        if architecture not in description or ("Mach-O" if platform == "MACOS_ARM64" else "PE32+") not in description:
            parser.error(f"{source} has the wrong architecture for {platform}")
        with source.open("rb") as binary:
            digest = hashlib.file_digest(binary, "sha256").hexdigest()
        env[f"CALL_FIXES_{platform}_URL"] = f"{args.base_url.rstrip('/')}/{name}"
        env[f"CALL_FIXES_{platform}_SHA256"] = digest
        shutil.copyfile(source, args.out / name)
        print(f"{digest}  {name}", flush=True)
    packed = subprocess.run(
        [args.plugin_pack, "--dev", Path(__file__).resolve().parent, "--out", args.out.resolve()],
        env=env,
        check=True,
        stdout=subprocess.PIPE,
        text=True,
    )
    plugin = json.loads(packed.stdout)
    if plugin["name"] != "call-fixes":
        raise ValueError(f"Unexpected plugin name: {plugin['name']}")
    wasm = args.out / "call-fixes.wasm"
    with wasm.open("rb") as binary:
        digest = hashlib.file_digest(binary, "sha256").hexdigest()
    entry = {
        "name": plugin["name"],
        "description": plugin["manifest"]["description"],
        "platform": ["desktop"],
        "format": "wasm",
        "url": f"{args.base_url.rstrip('/')}/{wasm.name}",
        "sha256": digest,
    }
    (args.out / "external.json").write_text(json.dumps([entry], indent=2) + "\n")
    print(f"{digest}  {wasm.name}", flush=True)


if __name__ == "__main__":
    main()
