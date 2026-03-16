#include <map>

#include "TFile.h"
#include "TObject.h"
#include "TTree.h"

struct TreeStlMapObject : public TObject {
    std::map<int, int> values;

    ClassDef(TreeStlMapObject, 1);
};

void generate_tree_stl_map_object() {
    TFile file("tests/fixtures/data/tree_stl_map_object.root", "RECREATE");
    TTree tree("Events", "Events");

    auto* object = new TreeStlMapObject();
    tree.Branch("value", &object, 32000, 0);

    object->values.clear();
    object->values[1] = 10;
    object->values[3] = 30;
    tree.Fill();

    object->values.clear();
    object->values[2] = 20;
    object->values[4] = 40;
    object->values[8] = 80;
    tree.Fill();

    tree.Write();
    delete object;
    file.Close();
}
