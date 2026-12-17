"""Compare uproot's view of a STAR event before and after a froot rewrite."""
import hashlib
from pathlib import Path
import sys

import numpy as np
import uproot
from uproot.models.TTable import Model_TTable


class Model_StIOEvent(uproot.model.Model):
    def read_members(self, chunk, cursor, context, file):
        klass = file.class_named("TObject")
        self._bases.append(klass.read(chunk, cursor, context, file, self._file, self))
        self._members["event"] = uproot.deserialization.read_object_any(
            chunk, cursor, context, file, self._file, self
        )


def tables(path, key):
    aliases = ("g2t_event", "particle", "g2t_vertex", "g2t_track", "g2t_pythia",
               "g2t_tpc_hit", "g2t_ctf_hit", "g2t_emc_hit", "g2t_vpd_hit", "dst_bfc_status")
    models = dict(uproot.classes, StIOEvent=Model_StIOEvent)
    models.update({f"St_{alias}": Model_TTable for alias in aliases})
    with uproot.open(path, custom_classes=models) as file:
        header, *values = file[key].member("event")
        assert header.member("mRunNumber") == 123
        return [(v.member("fName"), v.data) for v in values]


if __name__ == "__main__":
    source, output = map(Path, sys.argv[1:])
    assert hashlib.sha256(source.read_bytes()).hexdigest() == (
        "5a1ca97459117ccda57ddf69381f379a53fce9674328273a863a3a50ad3db4d2"
    )
    before = tables(source, "geantBranch.0000000123.0000000322")
    after = tables(output, "event")
    assert len(before) == len(after) == 16
    for (name, a), (other, b) in zip(before, after):
        assert name == other and a.dtype == b.dtype
        np.testing.assert_array_equal(a.view(np.uint8), b.view(np.uint8))
    print(f"uproot compared {len(after)} tables and {sum(len(t) for _, t in after)} rows")
