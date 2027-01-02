"""Run selected ucmv tests on disposable macOS RAM disks."""

import json
import os
import plistlib
import re
import signal
import subprocess
import sys
import tempfile
import time
import uuid
from contextlib import contextmanager
from pathlib import Path

HDI = "/usr/bin/hdiutil"
DISK = "/usr/sbin/diskutil"
SECTORS = 262144  # 128 MiB
RAM = f"ram://{SECTORS}"
VOLUME_TESTS = {
    "APFS": None,
    "APFSX": None,
    "ExFAT": "tests::exfat_rejects_renames",
    "FAT32": "tests::fat32_rejects_renames",
}


def build():
    output = subprocess.check_output([
        "cargo", "test", "--locked", "--bin", "ucmv", "--no-run",
        "--message-format=json-render-diagnostics",
    ])
    (binary,) = [item["executable"] for item in map(json.loads, output.splitlines())
                 if item.get("executable") and item["target"]["name"] == "ucmv"]
    listing = subprocess.check_output([binary, "--list"], text=True).splitlines()
    for test in VOLUME_TESTS.values():
        if test and f"{test}: test" not in listing:
            raise RuntimeError(f"Missing test: {test}")
    return binary


def plist(*args):
    return plistlib.loads(subprocess.check_output(args, start_new_session=True))


def stop(signum, frame):
    raise SystemExit(128 + signum)


@contextmanager
def defer_interrupts():
    # Finish attaching or detaching before handling a terminal interrupt.
    pending = []
    previous = {sig: signal.signal(sig, lambda n, _: pending.append(n))
                for sig in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP)}
    try:
        yield
    finally:
        for sig, handler in previous.items():
            signal.signal(sig, handler)
    if pending:
        raise SystemExit(128 + pending[0])


def ram_image(device):
    for image in plist(HDI, "info", "-plist")["images"]:
        if image.get("image-path") == RAM and any(
            part.get("dev-entry") == device for part in image["system-entities"]
        ):
            return image
    return None


def detach(device, owner):
    for delay in (0, 0.25, 0.5, 1, 2):
        time.sleep(delay)
        image = ram_image(device)
        if not image or (owner is not None and image.get("hdid-pid") != owner):
            raise RuntimeError(f"Cannot verify RAM disk identity: {device}")
        if subprocess.run([HDI, "detach", device], start_new_session=True).returncode == 0:
            return
    raise RuntimeError(f"RAM disk still attached. Check hdiutil info before retrying hdiutil detach {device}")


def test_volume(binary, filesystem, test):
    # Never accept a device or a mount path from the caller.
    label = "UC" + uuid.uuid4().hex[:8].upper()
    mount = Path("/Volumes") / label
    if mount.exists():
        raise RuntimeError(f"Mount point exists: {mount}")
    device = owner = None
    try:
        with defer_interrupts():
            attached = plist(HDI, "attach", "-nomount", "-plist", RAM)
            (entity,) = attached["system-entities"]
            node = entity["dev-entry"]
            if not re.fullmatch(r"/dev/disk[0-9]+", node):
                raise RuntimeError(f"Unexpected RAM disk attachment: {node!r}")
            device = node
            info = plist(DISK, "info", "-plist", device)
            image = ram_image(device)
            if not (image and info["WholeDisk"] and not info["Content"]
                    and info["BusProtocol"] == "Disk Image"
                    and info["TotalSize"] == SECTORS * 512):
                raise RuntimeError(f"Expected a blank RAM disk: {device}")
            owner = image.get("hdid-pid")
            subprocess.run([DISK, "eraseVolume", filesystem, label, device],
                           check=True, start_new_session=True)
        volume = plist(DISK, "info", "-plist", str(mount))
        stores = {part["APFSPhysicalStore"] for part in volume.get("APFSPhysicalStores", [])}
        if (volume["VolumeName"] != label or volume["MountPoint"] != str(mount)
                or info["DeviceIdentifier"] not in stores | {volume["ParentWholeDisk"]}):
            raise RuntimeError(f"Unexpected mount: {mount}")
        print(f"Testing {filesystem} on {device}", flush=True)
        with tempfile.TemporaryDirectory(dir=mount) as directory:
            probe = Path(directory) / "case"
            probe.touch()
            if probe.with_name("CASE").exists() != (filesystem != "APFSX"):
                raise RuntimeError(f"Unexpected case sensitivity on {mount}")
        args = ["--ignored", "--exact", test] if test else []
        subprocess.run(
            [binary, *args],
            env=dict(os.environ, TMPDIR=str(mount)),
            check=True,
        )
    finally:
        if device:
            with defer_interrupts():
                detach(device, owner)


if __name__ == "__main__":
    if sys.platform != "darwin":
        sys.exit("This task requires macOS.")

    signal.signal(signal.SIGTERM, stop)
    signal.signal(signal.SIGHUP, stop)
    binary = build()
    for filesystem, test in VOLUME_TESTS.items():
        test_volume(binary, filesystem, test)
