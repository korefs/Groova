"""Publish a complete, signed yt-dlp release to the dedicated Groova bucket."""
import base64
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from datetime import datetime, timedelta, timezone

UPSTREAM = "https://github.com/yt-dlp/yt-dlp/releases/latest/download"
KEY = Path(__file__).resolve().parents[2] / "src/ytdlp/yt-dlp.asc"
ASSETS = ("yt-dlp.exe", "yt-dlp_arm64.exe", "yt-dlp_macos", "yt-dlp_linux")
SOURCE = "yt-dlp.tar.gz"
LATEST = "yt-dlp/latest.json"


def fetch(path):
    subprocess.run(["curl", "-fsSL", "--retry", "3", "--max-time", "180",
                    "-o", path, f"{UPSTREAM}/{path.name}"], check=True)


def verify(sums):
    signature = sums.with_suffix(".sig")
    fetch(signature)
    keyring = sums.with_suffix(".gpg")
    subprocess.run(["gpg", "--batch", "--yes", "--dearmor", "-o", keyring, KEY], check=True)
    subprocess.run(["gpgv", "--keyring", keyring, signature, sums], check=True)
    return {"sums": sums.read_bytes().decode("ascii"),
            "signature": base64.b64encode(signature.read_bytes()).decode("ascii")}


def objects(manifest):
    hashes = {name: digest for digest, name in
              re.findall(r"^([0-9a-f]{64})  (\S+)$", manifest["sums"], re.MULTILINE)}
    return {name: f"yt-dlp/{hashes[name]}.bin" for name in (*ASSETS, SOURCE)}


def r2(operation, *args):
    account = os.environ["YTDLP_R2_ACCOUNT_ID"]
    command = ["aws", "--endpoint-url", f"https://{account}.r2.cloudflarestorage.com",
               "--region", "auto", "--output", "json", "s3api", operation,
               "--bucket", os.environ["YTDLP_R2_BUCKET"], *args]
    return json.loads(subprocess.check_output(command) or b"{}")


def publish(directory, manifest):
    wanted = objects(manifest)
    manifest = {**manifest, "source": "/" + wanted[SOURCE],
                "license": "https://www.gnu.org/licenses/gpl-3.0.html",
                "notices": "https://github.com/yt-dlp/yt-dlp/blob/master/THIRD_PARTY_LICENSES.txt"}
    listing = r2("list-objects-v2", "--prefix", "yt-dlp/")
    existing = {o["Key"]: o["LastModified"] for o in listing.get("Contents", [])}
    latest = directory / "latest.json"
    previous = {}
    if LATEST in existing:
        r2("get-object", "--key", LATEST, latest)
        previous = json.loads(latest.read_bytes())
        # Keep release-specific links on a manually seeded index.
        if previous.get("source") == manifest["source"] and previous.get("notices"):
            manifest["notices"] = previous["notices"]

    for name, key in wanted.items():
        if key in existing:
            continue
        path = directory / name
        fetch(path)
        if hashlib.sha256(path.read_bytes()).hexdigest() != Path(key).stem:
            raise ValueError(f"Checksum mismatch for {name}")
        r2("put-object", "--key", key, "--body", path,
           "--content-type", "application/octet-stream",
           "--content-disposition", f'attachment; filename="{name}"',
           "--cache-control", "public, max-age=31536000, immutable")

    # The previous release remains usable even if any transfer above failed.
    if previous != manifest:
        latest.write_text(json.dumps(manifest), encoding="ascii")
        r2("put-object", "--key", LATEST, "--body", latest,
           "--content-type", "application/json", "--cache-control", "public, max-age=3600")

    # Only a rotation gives us both releases to protect. On a recheck,
    # latest.json already describes the current files, even after a repair.
    if not previous:
        return
    prior = objects(previous)
    if prior == wanted:
        return
    keep = set(wanted.values()) | set(prior.values())
    cutoff = datetime.now(timezone.utc) - timedelta(days=30)
    for key, modified in existing.items():
        if key not in keep and re.fullmatch(r"yt-dlp/[0-9a-f]{64}\.bin", key):
            if datetime.fromisoformat(modified.replace("Z", "+00:00")) < cutoff:
                r2("delete-object", "--key", key)


if __name__ == "__main__":
    sums = Path(sys.argv[1]).resolve()
    publish(sums.parent, verify(sums))
