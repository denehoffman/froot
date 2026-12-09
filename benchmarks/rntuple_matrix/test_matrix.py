import unittest

from matrix import expected


class ExpectedValues(unittest.TestCase):
    def test_small_native_projection_counts_only_selected_values(self):
        # Two entries have ids -4096 and -4023. Row hashes start at 1 and 2.
        result = expected("native", "project", 2)
        self.assertEqual(result, {"entries": 2, "words": 2, "logical_bytes": 8,
                                  "digest": (1000003 ^ 4294963204) + (2000006 ^ 4294963277)})

    def test_attribute_projection_counts_matches_without_user_values(self):
        # The query 16..48 contains 22..33 and 33..44, at ordinals 2 and 3.
        self.assertEqual(expected("attributes", "project", 65),
                         {"entries": 2, "words": 2, "logical_bytes": 16,
                          "digest": (3000009 ^ 10) + (4000012 ^ 11)})


if __name__ == "__main__":
    unittest.main()
