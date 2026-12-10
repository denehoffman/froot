import sys

import numpy as np
import uproot

with uproot.recreate(sys.argv[1]) as output:
    tree = output.mktree("events", {"event_id": "uint64", "Weight": "float32"})
    tree.extend(
        {
            "event_id": np.array([1 << 63, (1 << 63) + 1], dtype=np.uint64),
            "Weight": np.array([-0.5, 1.25], dtype=np.float32),
        }
    )
