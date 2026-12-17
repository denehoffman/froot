import unittest

from run import checked_measurement, summarize


class QualificationTests(unittest.TestCase):
    def test_wrong_or_unverified_work_stays_out_of_timing_summary(self):
        expected = {"entries": 2, "sum": 4, "weighted_sum": 7}
        good = {"elapsed_ns": 20, "rss_kib": 10, "reduction": expected}
        wrong = {**good, "elapsed_ns": 1, "reduction": {**expected, "sum": 99}}
        valid_read = checked_measurement("read", good, expected)
        invalid_read = checked_measurement("read", wrong, expected)
        invalid_write = checked_measurement("write", good, expected)
        valid_write = checked_measurement("write", good, expected, {"reduction": expected, "finalized": True})

        self.assertTrue(valid_read["valid"])
        self.assertTrue(valid_write["valid"])
        self.assertFalse(invalid_read["valid"])
        self.assertFalse(invalid_write["valid"])
        summary = summarize([valid_read, invalid_read, invalid_write, valid_write], 8)
        self.assertEqual(summary["valid_trials"], 2)
        self.assertEqual(summary["invalid_trials"], 2)
        self.assertEqual(summary["elapsed_ns"]["median"], 20)


if __name__ == "__main__":
    unittest.main()
