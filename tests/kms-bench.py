"""Headless client regression and synthetic log checks. No KMS measurements."""
import subprocess
import tempfile
import sys
from pathlib import Path
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import bench


def trace(path):
    lines = ["KMS timing monotonic=1 clock_khz=60000 htotal=1000 vtotal=1000 flags=0 vscan=0"]
    calls = []
    if path != "cpu":
        lines += ["X12 EGL scanout enabled=true", "X12 EGL compositor: Mesa Intel fixture"]
    seq = 2**32 - 20
    for i in range(bench.WARM + bench.COUNT):
        seq += 3 if i in (2, 20) else 1
        us = (seq - 2**32 + 20) * 16667
        kind = "dumb" if path == "cpu" else "prime"
        lines.append(f"KMS flip seq={seq % 2**32} crtc=55 flip_us={us} callback_ns={us*1000} path={kind} "
                     "expected=7 active=7 verified=1")
        if path == "direct":
            lines.append("KMS client direct i915 snapshot retained")
        calls.append(f"frame {i} {(us-5000)*1000} {(us+1000)*1000}")
    lines.append("KMS crtc=55 fb=1 origin=0,0 size=1366x768 verified=1")
    calls.append("verified final snapshot 293b4d")
    return "\n".join(lines), "\n".join(calls)


class Bench(unittest.TestCase):
    def test_single_image_reuse(self):
        root = Path(__file__).resolve().parents[1]
        with tempfile.TemporaryDirectory() as tmp:
            session = Path(tmp) / "session"
            server = subprocess.Popen([root / "target/release/x12-server", "--listen", session],
                                      stderr=subprocess.PIPE, text=True)
            try:
                self.assertEqual(server.stderr.readline().strip(), "Ready")
                for mode in ("headless-check", "headless-overlay"):
                    output = subprocess.check_output([root / "target/kms-bench", session / "display.sock",
                                                      "640x400", mode], text=True, timeout=10)
                    self.assertIn(f"PASS headless: {bench.WARM + bench.COUNT} alternating snapshots", output)
                    self.assertEqual("verified overlay" in output, mode == "headless-overlay")
                    self.assertNotIn("frame ", output)
            finally:
                server.terminate()
                server.wait(timeout=5)
                server.stderr.close()

    def test_profile(self):
        server, client = trace("gpu")
        for row in client.splitlines()[:-1]:
            begin = int(row.split()[2])
            server += (f"\nEGL profile layers=1 prepare_ns={begin+1000000} draw_ns={begin+1500000}"
                       f" export_ns={begin+2000000} ready_ns={begin+3000000}")
        result = bench.analyze("gpu", server, client, profile=True)
        stages = result["wall_stages_ms"]
        self.assertEqual(result["submit_to_ready_ms"]["median"], 3)
        self.assertEqual(stages["kms_to_callback"]["median"], 2)
        self.assertEqual(sum(stage["median"] for stage in stages.values()), 6)
        for bad in (server.replace("layers=1", "layers=2", 1), server.rsplit("\n", 1)[0],
                    server + "\n" + server.splitlines()[-1]):
            with self.assertRaises(RuntimeError):
                bench.analyze("gpu", bad, client, profile=True)

    def test_delayed_card_access(self):
        with (patch.object(bench, "active_console", return_value="3"),
              patch.object(bench.ctypes, "CDLL") as drm,
              patch.object(bench.os, "open", side_effect=[PermissionError(), 12, 13]),
              patch.object(bench.os, "close") as close,
              patch.object(bench.time, "sleep")):
            drm.return_value.drmIsMaster.side_effect = [0, 1]
            self.assertEqual(bench.check_console(), "3")
            self.assertEqual([c.args for c in close.call_args_list], [(12,), (13,)])

    def test_busy_display(self):
        with (patch.object(bench, "active_console", return_value="3"),
              patch.object(bench.ctypes, "CDLL") as drm,
              patch.object(bench.os, "open", return_value=12),
              patch.object(bench.os, "close") as close,
              patch.object(bench.time, "monotonic", side_effect=[0, 4])):
            drm.return_value.drmIsMaster.return_value = 0
            with self.assertRaisesRegex(RuntimeError, "Display in use"):
                bench.check_console()
            close.assert_called_once_with(12)

    def test_console_changed(self):
        with (patch.object(bench, "active_console", side_effect=["3", "4"]),
              patch.object(bench.ctypes, "CDLL"),
              patch.object(bench.os, "open", side_effect=PermissionError()),
              patch.object(bench.time, "sleep")):
            with self.assertRaisesRegex(RuntimeError, "Console changed"):
                bench.check_console()

    def test_intervals_and_wrap(self):
        for path in ("cpu", "gpu", "direct"):
            result = bench.analyze(path, *trace(path))
            self.assertEqual(result["refreshes_without_flip"], 2)
            self.assertEqual(result["intervals_with_gap"], 1)
            self.assertEqual(result["submit_to_flip_ms"]["median"], 5)
            self.assertEqual(result["submit_to_feedback_ms"]["p95"], 6)

    def test_drm_timestamp_can_lead_feedback(self):
        server, client = trace("cpu")
        stamps = [int(line.split()[4].split("=")[1]) for line in server.splitlines()
                  if line.startswith("KMS flip ")]
        for index, lead in ((44, 137), (60, 23)):
            us = stamps[index]
            server = server.replace(f"flip_us={us} ", f"flip_us={us+1000+lead} ")
        result = bench.analyze("cpu", server, client)
        self.assertEqual(result["drm_after_feedback_count"], 2)
        self.assertEqual(result["max_drm_lead_us"], 137)
        self.assertEqual(result["submit_to_flip_ms"]["max"], 6.137)
        self.assertEqual(result["samples"], 60)

    def test_reject_bad_evidence(self):
        server, client = trace("direct")
        for original, replacement in (("active=7", "active=8"), ("monotonic=1", "monotonic=0"),
                                      ("path=prime", "path=dumb"), ("KMS crtc=", "lost "),
                                      ("KMS client", "lost "), ("flip_us=16667 ", "flip_us=10 "),
                                      ("callback_ns=16667000 ", "callback_ns=0 "),
                                      ("Mesa Intel", "llvmpipe"), ("enabled=true", "disabled")):
            with self.subTest(original=original), self.assertRaises(RuntimeError):
                bench.analyze("direct", server.replace(original, replacement, 1), client)
        with self.assertRaises(RuntimeError):
            bench.analyze("direct", server, client.replace("frame 59 ", ""))


if __name__ == "__main__":
    unittest.main()
