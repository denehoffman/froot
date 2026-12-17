import unittest
from unittest.mock import patch

from propose import choose, limits, reference_proposals, samples_summary, verify_primitive_retest


def sample(trial, elapsed):
    return {"trial": trial, "status": "qualified",
            "measurement": {"elapsed_ns": elapsed, "rss_kib": 3400, "accounted_peak": 100_000,
                            "destination_accounted_peak": 300_000}}


def summary(times):
    return samples_summary([sample(i, elapsed) for i, elapsed in enumerate(times, 1)],
                           lambda attempt: attempt["status"] == "qualified", 50, 200)


class CandidatePolicy(unittest.TestCase):
    def test_proposes_separate_owner_and_rss_limits_from_seven_stable_trials(self):
        evidence = summary([98_000, 99_000, 100_000, 100_000, 101_000, 102_000, 103_000])
        proposal = limits(evidence, 50, 200)
        self.assertEqual(evidence["stability"], "stable")
        self.assertEqual(proposal["elapsed_median_ns_ceiling"], 125_000)
        self.assertEqual(proposal["accounted_peak_ceiling"], 131_072)
        self.assertEqual(proposal["destination_accounted_peak_ceiling"], 393_216)
        self.assertEqual(proposal["rss_kib_ceiling"], 4096)

    def test_retains_an_invalid_trial_and_withholds_limits(self):
        samples = [sample(i, 1000) for i in range(1, 8)]
        samples[2] = {"trial": 3, "status": "failed", "reason": "writer output differed"}
        evidence = samples_summary(samples, lambda attempt: attempt["status"] == "qualified", 50, 200)
        self.assertEqual(evidence["stability"], "incomplete")
        self.assertEqual(evidence["failed"], [{"trial": 3, "reason": "writer output differed"}])
        self.assertIsNone(limits(evidence, 50, 200))

    def test_retains_a_verified_slow_sample_and_withholds_limits(self):
        evidence = summary([1000, 1000, 1000, 1000, 1000, 1000, 1800])
        self.assertEqual(evidence["stability"], "unstable")
        self.assertEqual(evidence["elapsed_ns"]["max"], 1800)
        self.assertEqual(evidence["qualified"], 7)
        self.assertIsNone(limits(evidence, 50, 200))

    def test_requires_owner_measurements_when_proposing_froot_limits(self):
        attempt = sample(1, 1_000)
        del attempt["measurement"]["destination_accounted_peak"]
        with self.assertRaisesRegex(ValueError, "destination_accounted_peak"):
            samples_summary([attempt], lambda attempt: True, 50, 200,
                            owner_metrics=("accounted_peak", "destination_accounted_peak"))

    def test_withholds_a_stable_reference_limit_when_the_replay_is_unstable(self):
        row = {"suite": "primitives", "profile": "sustained", "phase": "write", "mode": "zlib",
               "engine": "froot", "threads": 1, "candidate_limits": {"elapsed_median_ns_ceiling": 1000}}
        replay = {**row, "measurements": {"stability": "unstable"}}
        with patch("propose.reference_rows", return_value=[row]):
            self.assertIsNone(next(reference_proposals(None, None, [replay]))["candidate_limits"])

    def test_rejects_a_primitive_replay_from_a_different_fixture(self):
        report = {"settings": {}, "software": {}, "sources": {}, "runtime_tree_modified": False,
                  "profiles": {"startup": {"fixture": {"file": "original hash"}, "expected": {}}}}
        retest = {**report, "profiles": {"startup": {"fixture": {"file": "different hash"}, "expected": {}}}}
        with self.assertRaisesRegex(ValueError, "different fixture for startup"):
            verify_primitive_retest(report, retest)

    def test_selects_the_lower_owner_peak_within_both_workloads_speed_window(self):
        rows = []
        for mode, config, elapsed, peak in (
            ("full", 128, 1600, 10), ("project", 128, 1550, 10),
            ("full", 512, 1050, 20), ("project", 512, 1080, 20),
            ("full", 2048, 1000, 30), ("project", 2048, 1000, 30),
        ):
            rows.append({"profile": "sustained", "phase": "read", "mode": mode,
                         "settings": {"events": config, "decoded_bytes": 65536},
                         "measurements": {"stability": "stable", "elapsed_ns": {"median": elapsed},
                                          "accounted_peak": {"max": peak}}})
        chosen = choose(rows, "read", ("full", "project"))
        self.assertEqual(chosen["settings"]["events"], 512)
        self.assertEqual(chosen["worst_median_ratio_to_fastest"], 1.08)


if __name__ == "__main__":
    unittest.main()
