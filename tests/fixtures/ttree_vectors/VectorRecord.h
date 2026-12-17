#pragma once
#include <vector>
#include <Rtypes.h>

struct VectorRecord {
    int tag;
    std::vector<int> items;
    ClassDefNV(VectorRecord, 1);
};
