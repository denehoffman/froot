#include <map>

#include "TFile.h"
#include "TObject.h"

struct StlMapObject : public TObject {
    std::map<int, int> values;

    ClassDef(StlMapObject, 1);
};

void generate_stl_map_object() {
    TFile file("tests/fixtures/data/stl_map_object.root", "RECREATE");
    StlMapObject object;
    object.values[1] = 10;
    object.values[2] = 20;
    object.values[4] = 40;
    file.WriteObject(&object, "object");
    file.Close();
}
