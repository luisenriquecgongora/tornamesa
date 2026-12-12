"""Tests for keeping Cargo.lock's own version in step with Cargo.toml."""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from sync_lock_version import package_name_and_version, sync  # noqa: E402

TOML = '[package]\nname = "tornamesa"\nversion = "0.3.0"\nedition = "2021"\n\n[dependencies]\nserde = { version = "1" }\n'
LOCK = (
    '[[package]]\nname = "serde"\nversion = "1.0.0"\n\n'
    '[[package]]\nname = "tornamesa"\nversion = "0.2.0"\ndependencies = [\n "serde",\n]\n'
)


class TestSync(unittest.TestCase):
    def test_reads_the_package_not_a_dependency(self):
        self.assertEqual(package_name_and_version(TOML), ("tornamesa", "0.3.0"))

    def test_bumps_only_the_app_line(self):
        new, changed = sync(LOCK, "tornamesa", "0.3.0")
        self.assertTrue(changed)
        self.assertIn('name = "tornamesa"\nversion = "0.3.0"', new)
        self.assertIn('name = "serde"\nversion = "1.0.0"', new, "dependencies untouched")

    def test_no_change_when_in_step(self):
        self.assertEqual(sync(LOCK, "tornamesa", "0.2.0"), (LOCK, False))

    def test_missing_package_fails(self):
        with self.assertRaises(SystemExit):
            sync(LOCK, "other", "1.0.0")


if __name__ == "__main__":
    unittest.main()
