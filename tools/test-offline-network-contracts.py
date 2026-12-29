# SPDX-License-Identifier: AGPL-3.0-only
"""Compare checked-in provenance and subscription artifacts without an SDK or a network."""
import base64
import hashlib
import json
import os
import re
import unittest
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
REVISION = "c32952d7586676fec10f71a30b22969cb24881f3"
WINDOWS = {"24h": ("Last24Hours", 8640), "30d": ("Last30Days", 133920),
           "90d": ("Last90Days", 393120)}


def read(path):
    return (ROOT / path).read_text(encoding="utf-8")


class OfflineNetworkContracts(unittest.TestCase):
    def test_pinned_node_subscription_rules(self):
        """Use only the go.sum-authenticated node source archive in an existing cache."""
        module = "github.com/nknorg/nkn/v2"
        release = "v2.2.1-0.20240509224846-24ade56074a3"
        self.assertIn(f"{module} {release}\n", read("tools/nkn-usage-checkin/go.mod"))
        cache = Path(os.environ.get("GOMODCACHE") or Path.home() / "go/pkg/mod")
        source = cache / "cache/download" / module / "@v" / (release + ".zip")
        if not source.is_file():
            self.skipTest("Pinned node source unavailable offline; chain rules not checked")
        with zipfile.ZipFile(source) as archive:
            files = archive.namelist()
            self.assertEqual(len(files), len(set(files)))
            # Go's h1 hashes the sorted file digests and module-prefixed pathnames.
            manifest = hashlib.sha256()
            for name in sorted(files):
                digest = hashlib.sha256(archive.read(name)).hexdigest()
                manifest.update(f"{digest}  {name}\n".encode())
            checksum = base64.b64encode(manifest.digest()).decode()
            self.assertIn(f"{module} {release} h1:{checksum}",
                          read("tools/nkn-usage-checkin/go.sum").splitlines())
            prefix = f"{module}@{release}/"
            config = archive.read(prefix + "config/config.go").decode()
            lookup = archive.read(prefix + "config/heightdepvar.go").decode()
            validator = archive.read(prefix + "chain/txvalidator/txvalidator.go").decode()
        self.assertRegex(config, r"ConsensusDuration\s*=\s*20 \* time.Second")
        self.assertRegex(config, r"MaxSubscribeDuration = HeightDependentInt32\{\s*"
                         r"Height: \[\]uint32\{245000, 0\},\s*Values: \[\]int32\{400000, 65535\}")
        self.assertIn("if height >= h {", lookup)
        self.assertIn("return hdi.Values[i]", lookup)
        self.assertIn("maxDuration := config.MaxSubscribeDuration.GetValueAtHeight(height)", validator)
        self.assertIn("pld.Duration > uint32(maxDuration)", validator)
        self.assertIn("verifyPubSubTopic(pld.Topic, height)", validator)
        topic_rules = config.split("AllowSubscribeTopicRegex =", 1)[1].split("Values: []string{", 1)[1]
        patterns = re.findall(r'"([^"]+)"', topic_rules.splitlines()[0])
        self.assertEqual(len(patterns), 2)
        for key, (_, duration) in WINDOWS.items():
            self.assertTrue(0 < duration <= 400000)
            for pattern in patterns:
                self.assertRegex("rustsimhub-usage-v1-" + key, pattern)

    def test_pinned_upstream_and_sdk_manifests_agree(self):
        sources = {}
        for path, count in [("docs/nkn/fixed-upstream.json", 23),
                            ("tools/nkn-build/sdk-evaluation/source-manifest.json", 31)]:
            manifest = json.loads(read(path))
            self.assertEqual(manifest["repository"], "Viper-Boss/nknguard")
            self.assertEqual(manifest["commit"], REVISION)
            files = {item["path"]: item for item in manifest["files"]}
            self.assertEqual(len(files), len(manifest["files"]))
            self.assertEqual(len(files), count)
            for name, item in files.items():
                digest = item["sha256"]
                blob = item.get("git_blob", item.get("sha"))
                size = item.get("bytes", item.get("size"))
                self.assertRegex(digest, r"^[a-f0-9]{64}$")
                self.assertRegex(blob, r"^[a-f0-9]{40}$")
                self.assertGreater(size, 0)
                spec = (digest, blob, size)
                self.assertEqual(sources.setdefault(name, spec), spec, name)
        self.assertEqual(len(sources), 50)
        for path in ("LICENSE", "third_party/nkn-sdk-go/LICENSE", "third_party/ncp-go/LICENSE",
                     "pkg/membership/membership.go", "pkg/discovery/dht/dht.go",
                     "pkg/wireguard/manager.go", "pkg/wireguard/userspace/userspace.go"):
            self.assertIn(path, sources)

    def test_subscription_windows_agree_across_signers_and_fixtures(self):
        protocol = read("crates/usage-stats/src/protocol.rs")
        service = read("tools/nkn-usage-checkin/main.go")
        expected = {}
        for key, (variant, blocks) in WINDOWS.items():
            topic = "rustsimhub-usage-v1-" + key
            expected[topic] = blocks
            self.assertIn(f'Self::{variant} => "{topic}"', protocol)
            self.assertIn(f'Self::{variant} => {blocks:_},', protocol)
        windows = re.findall(r'\{\s*"([^"]+)",\s*(\d+)\s*\}', service)
        self.assertEqual(len(windows), len(WINDOWS))
        self.assertEqual({topic: int(n) for topic, n in windows}, expected)
        fixture = json.loads(read("tools/nkn-build/usage-vectors/vectors.json"))
        self.assertEqual(fixture["http_calls"], 0)
        covered = set()
        for vector in fixture["vectors"]:
            intent = vector["intent"]
            self.assertEqual(set(intent), {"version", "public_key", "topic", "window",
                                          "subscription_blocks", "renewal_period"})
            self.assertEqual(intent["version"], 1)
            self.assertEqual(intent["topic"], "rustsimhub-usage-v1-" + intent["window"])
            self.assertEqual(expected[intent["topic"]], intent["subscription_blocks"])
            self.assertEqual(json.loads(vector["meta"]), intent)
            covered.add(intent["window"])
        self.assertEqual(covered, WINDOWS.keys())


if __name__ == "__main__":
    unittest.main()
