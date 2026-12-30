import contextlib
import io
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from tools import generate_packet_ids


ROOT = Path(__file__).resolve().parents[1]
REPORT = ROOT / "tests/fixtures/packet_ids_report.json"


class GeneratePacketIdsTests(unittest.TestCase):
    @patch.object(generate_packet_ids.lab, "version_info", return_value={"name": "test", "protocol_version": 1})
    def test_check_accepts_translated_output_and_preserves_stale_output(self, _version_info):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "ids.rs"
            args = ["--report", str(REPORT), "--out", str(output)]

            self.assertEqual(generate_packet_ids.main(args), 0)
            generated = output.read_text(encoding="utf-8")
            translated = generated.replace("\n", "\r\n").encode("utf-8")
            output.write_bytes(translated)
            self.assertEqual(generate_packet_ids.main([*args, "--check"]), 0)
            self.assertEqual(output.read_bytes(), translated)

            stale = b"stale packet ids\n"
            output.write_bytes(stale)
            error = io.StringIO()
            with contextlib.redirect_stderr(error):
                self.assertEqual(generate_packet_ids.main([*args, "--check"]), 1)
            self.assertIn("is stale", error.getvalue())
            self.assertEqual(output.read_bytes(), stale)


if __name__ == "__main__":
    unittest.main()
