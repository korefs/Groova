import hashlib
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import yt_dlp_mirror as mirror


def release(version):
    sums = "".join(f"{hashlib.sha256((version + name).encode()).hexdigest()}  {name}\n"
                   for name in (*mirror.ASSETS, mirror.SOURCE))
    return {"sums": sums, "signature": "tested by the desktop fixture"}


class Publish(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.directory = Path(tmp.name)
        self.bucket = {}
        self.writes = []
        self.version = "1"
        for name, handler in (("r2", self.r2), ("fetch", self.fetch)):
            mock = patch.object(mirror, name, handler)
            mock.start()
            self.addCleanup(mock.stop)

    def fetch(self, path):
        path.write_bytes((self.version + path.name).encode())

    def r2(self, operation, *args):
        if operation == "list-objects-v2":
            return {"Contents": [{"Key": key, "LastModified": "2020-01-01T00:00:00Z"}
                                 for key in self.bucket]}
        key = args[1]
        if operation == "get-object":
            args[-1].write_bytes(self.bucket[key])
        elif operation == "put-object":
            self.bucket[key] = args[3].read_bytes()
            self.writes.append(key)
        elif operation == "delete-object":
            del self.bucket[key]
        else:
            self.fail(operation)

    def test_manifest_last_and_evicted_receipt_does_not_trigger_writes(self):
        mirror.publish(self.directory, release("1"))
        self.assertEqual(self.writes[-1], mirror.LATEST)
        self.assertEqual(len(self.writes), len(mirror.ASSETS) + 2)
        index = json.loads(self.bucket[mirror.LATEST])
        self.assertIn("license", index)
        self.assertIn("notices", index)
        index["notices"] = "https://github.com/yt-dlp/yt-dlp/blob/2026.12.12/THIRD_PARTY_LICENSES.txt"
        self.bucket[mirror.LATEST] = json.dumps(index).encode()
        self.writes.clear()
        with patch.object(mirror, "fetch", side_effect=AssertionError):
            mirror.publish(self.directory, release("1"))
        self.assertEqual(self.writes, [])

    def test_corrupt_transfer_does_not_switch_manifest_and_retry_resumes(self):
        mirror.publish(self.directory, release("1"))
        self.version = "2"
        wanted = mirror.objects(release("2"))
        self.writes.clear()
        def partial(path):
            if path.name == mirror.ASSETS[1]:
                path.write_bytes(b"broken")
            else:
                self.fetch(path)
        with patch.object(mirror, "fetch", partial), self.assertRaises(ValueError):
            mirror.publish(self.directory, release("2"))
        self.assertEqual(self.writes, [wanted[mirror.ASSETS[0]]])
        self.assertEqual(json.loads(self.bucket[mirror.LATEST])["sums"], release("1")["sums"])
        mirror.publish(self.directory, release("2"))
        self.assertEqual(self.writes, [*wanted.values(), mirror.LATEST])

    def test_rechecking_the_same_release_preserves_the_previous_files(self):
        for self.version in ("1", "2"):
            mirror.publish(self.directory, release(self.version))
        before = self.bucket.copy()
        self.writes.clear()
        mirror.publish(self.directory, release("2"))
        self.assertEqual(self.writes, [])
        self.assertEqual(self.bucket, before)

        # Repairing a missing file and refreshing metadata isn't a rotation.
        missing = mirror.objects(release("2"))[mirror.ASSETS[0]]
        del self.bucket[missing]
        mirror.publish(self.directory, {**release("2"), "signature": "renewed"})
        self.assertEqual(self.writes, [missing, mirror.LATEST])
        self.assertEqual(set(self.bucket), set(before))

    def test_expiry_preserves_current_previous_and_unrelated_keys(self):
        self.bucket["yt-dlp/other.bin"] = b"unmanaged"
        for self.version in ("1", "2", "3"):
            mirror.publish(self.directory, release(self.version))
        self.assertEqual(set(self.bucket), {"yt-dlp/other.bin", mirror.LATEST,
                         *mirror.objects(release("2")).values(), *mirror.objects(release("3")).values()})
