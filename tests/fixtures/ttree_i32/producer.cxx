// Independent ROOT oracle; never linked into the Rust runtime.
#include <TFile.h>
#include <TTree.h>
#include <TBranch.h>
#include <TLeaf.h>
#include <TKey.h>
#include <TROOT.h>
#include <fstream>
#include <limits>
#include <stdexcept>
#include <string>
#include <vector>

const std::vector<int> values = {0, -1, 1, std::numeric_limits<int>::min(),
    std::numeric_limits<int>::max(), 42, -42, 100, -100, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16};

void generate(const std::string &name, bool empty, bool mixed) {
    TFile file((name + ".root").c_str(), "RECREATE", "i32 batch fixture", 0);
    TTree tree("events", "scalar i32 events");
    int value = 0, fixed[2] = {1, 2}; float other = 3.5;
    auto branch = tree.Branch("value.I", &value, "value.I/I", 128);
    if (mixed) {
        tree.Branch("unselected", &other, "unselected/F", 128);
        tree.Branch("fixed", fixed, "fixed[2]/I", 128);
    }
    for (size_t i = 0; !empty && i < values.size(); ++i) {
        value = values[i];
        if (tree.Fill() <= 0) throw std::runtime_error("fill failed");
        if ((i + 1) % 7 == 0) tree.FlushBaskets();
    }
    tree.Write();
    file.Close();
}

void verify(const std::string &name, bool empty, bool mixed, std::ostream &out) {
    TFile file((name + ".root").c_str(), "READ");
    if (file.IsZombie() || file.TestBit(TFile::kRecovered) || file.GetEND() != file.GetSize())
        throw std::runtime_error("fixture is not finalized");
    auto tree = file.Get<TTree>("events");
    if (!tree || tree->GetEntries() != (empty ? 0 : values.size()) ||
        tree->GetListOfBranches()->GetEntries() != (mixed ? 3 : 1))
        throw std::runtime_error("tree shape differs");
    int value = 0;
    tree->SetBranchAddress("value.I", &value);
    for (long long i = 0; i < tree->GetEntries(); ++i) {
        if (tree->GetEntry(i) <= 0 || value != values[i]) throw std::runtime_error("value differs");
    }
    auto key = file.GetKey("events");
    if (key->GetObjlen() != key->GetNbytes() - key->GetKeylen())
        throw std::runtime_error("compressed tree metadata");
    out << "{\"path\":\"" << name << ".root\",\"entries\":" << tree->GetEntries()
        << ",\"tree_offset\":" << key->GetSeekKey() << ",\"key_bytes\":" << key->GetKeylen()
        << ",\"object_bytes\":" << key->GetObjlen() << ",\"branches\":[";
    for (int j = 0; j < tree->GetListOfBranches()->GetEntries(); ++j) {
        if (j) out << ',';
        auto branch = static_cast<TBranch *>(tree->GetListOfBranches()->At(j));
        auto leaf = static_cast<TLeaf *>(branch->GetListOfLeaves()->At(0));
        out << "{\"name\":\"" << branch->GetName() << "\",\"class\":\"" << branch->ClassName()
            << "\",\"leaf_class\":\"" << leaf->ClassName() << "\",\"length\":" << leaf->GetLenStatic()
            << ",\"basket_capacity\":" << branch->GetMaxBaskets() << ",\"baskets\":[";
        for (int b = 0; b < branch->GetWriteBasket(); ++b) {
            if (b) out << ',';
            out << "{\"offset\":" << branch->GetBasketSeek(b) << ",\"bytes\":" << branch->GetBasketBytes()[b]
                << ",\"start\":" << branch->GetBasketEntry()[b] << ",\"end\":" << branch->GetBasketEntry()[b+1] << '}';
        }
        out << "]}";
    }
    out << "]}";
    tree->ResetBranchAddresses();
}

int main(int argc, char **argv) {
    if (std::string(gROOT->GetVersion()) != "6.40.04" || argc != 2)
        throw std::runtime_error("ROOT 6.40.04 and generate|verify required");
    bool create = std::string(argv[1]) == "generate";
    std::ofstream out("inventory.json"); out << '[';
    int i = 0;
    for (const auto &name : {"events", "empty", "mixed"}) {
        bool empty = std::string(name) == "empty", mixed = std::string(name) == "mixed";
        if (create) generate(name, empty, mixed);
        if (i++) out << ',';
        verify(name, empty, mixed, out);
    }
    out << "]\n";
}
