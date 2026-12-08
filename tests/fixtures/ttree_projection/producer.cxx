#include <TBranch.h>
#include <TFile.h>
#include <TLeaf.h>
#include <TLeafC.h>
#include <TLorentzVector.h>
#include <TROOT.h>
#include <TTree.h>
#include <iostream>
#include <stdexcept>
#include <string>

constexpr int rows = 2048;

void require(bool valid, const char *message) {
    if (!valid) throw std::runtime_error(message);
}

void generate(const char *path) {
    TFile file(path, "RECREATE", "", 0);
    TTree tree("events", "");
    int x = 0;
    double y = 0.;
    TLorentzVector vector;
    auto *particle = &vector;
    float unrelated[2] = {0., 1.};
    auto *first = tree.Branch("x", &x, "x/I", 12000);
    auto *second = tree.Branch("y", &y, "y/D", 16000);
    auto *record = tree.Branch("p4", "TLorentzVector", &particle, 20000, 0);
    auto *unselected = tree.Branch("unrelated", unrelated, "unrelated[2]/F", 25000);
    require(first && second && record && unselected, "create projection branches");
    for (int row = 0; row < rows; ++row) {
        x = 3 * row - 10;
        y = row + .25;
        vector.SetPxPyPzE(row + .125, -row - .5, row + .75, row + 10.);
        vector.SetUniqueID(row + 7);
        require(tree.Fill() > 0, "fill projection entry");
        if (row == 511 || row == 1279) require(first->FlushBaskets() >= 0, "flush x");
        if (row == 767 || row == 1791) require(second->FlushBaskets() >= 0, "flush y");
        if (row % 128 == 127) require(record->FlushBaskets() >= 0, "flush p4");
    }
    require(tree.Write() > 0, "write projection tree");
}

void verify(const char *path) {
    TFile file(path, "READ");
    require(!file.IsZombie() && !file.TestBit(TFile::kRecovered) && file.GetEND() == file.GetSize(),
            "projection file did not reopen normally");
    auto *tree = file.Get<TTree>("events");
    require(tree && tree->GetEntries() == rows, "entry extent differs");
    int x = 0;
    double y = 0.;
    TLorentzVector *particle = nullptr;
    require(tree->SetBranchAddress("x", &x) == 0 && tree->SetBranchAddress("y", &y) == 0 &&
            tree->SetBranchAddress("p4", &particle) == 0, "bind projection members");
    for (int row = 0; row < rows; ++row) {
        require(tree->GetEntry(row) > 0 && x == 3 * row - 10 && y == row + .25 &&
                particle && particle->X() == row + .125 && particle->Y() == -row - .5 &&
                particle->Z() == row + .75 && particle->E() == row + 10. &&
                particle->GetUniqueID() == unsigned(row + 7), "projection value differs");
    }
    tree->ResetBranchAddresses();
    delete particle;
    for (auto name : {"x", "y", "p4", "unrelated"}) {
        auto *branch = tree->GetBranch(name);
        for (int i = 0; i < branch->GetWriteBasket(); ++i) {
            std::cout << name << ' ' << branch->GetBasketSeek(i) << ' ' << branch->GetBasketBytes()[i]
                      << ' ' << branch->GetBasketEntry()[i] << ' '
                      << branch->GetBasketEntry()[i + 1] << '\n';
        }
    }
}

void verify_output(const char *path) {
    TFile file(path, "READ");
    require(!file.IsZombie() && !file.TestBit(TFile::kRecovered) && file.GetEND() == file.GetSize(),
            "projected writer output did not reopen normally");
    auto *tree = file.Get<TTree>("projected");
    require(tree && tree->GetEntries() == 4 && tree->GetListOfBranches()->GetEntriesFast() == 1,
            "projected output schema or extent differs");
    TLorentzVector *p4 = nullptr;
    require(tree->SetBranchAddress("p4", &p4) == 0, "bind projected output");
    for (int entry = 0; entry < 4; ++entry) {
        const int row = 127 + entry;
        require(tree->GetEntry(entry) > 0 && p4 && p4->X() == row + .125 && p4->Y() == -row - .5 &&
                p4->Z() == row + .75 && p4->E() == row + 10. && p4->GetUniqueID() == unsigned(row + 7),
                "projected output differs");
    }
    tree->ResetBranchAddresses();
    delete p4;
}

void verify_converted(const char *path) {
    TFile file(path, "READ");
    require(!file.IsZombie() && !file.TestBit(TFile::kRecovered) && file.GetEND() == file.GetSize(),
            "converted file did not reopen normally");
    auto *tree = file.Get<TTree>("converted");
    require(tree && tree->GetEntries() == 8 && tree->GetListOfBranches()->GetEntriesFast() == 1,
            "converted tree schema or extent differs");
    auto *branch = tree->GetBranch("flat");
    require(branch && branch->GetListOfLeaves()->GetEntriesFast() == 3, "flattened branch differs");
    auto *px = branch->GetLeaf("px");
    auto *number = branch->GetLeaf("event_number");
    auto *category = branch->GetLeaf("category");
    require(px && std::string(px->GetTypeName()) == "Double_t" &&
            number && std::string(number->GetTypeName()) == "Char_t" &&
            category && std::string(category->GetTypeName()) == "UShort_t", "converted leaf types differ");
    for (int entry = 0; entry < 8; ++entry) {
        const int source = 41 + entry % 4;
        require(tree->GetEntry(entry) > 0 && px->GetValue() == source + .125 &&
                number->GetValue() == 3 * source - 10 && category->GetValue() == 7,
                "converted row differs");
    }
}

void verify_text(const char *path) {
    TFile file(path, "READ");
    require(!file.IsZombie() && !file.TestBit(TFile::kRecovered) && file.GetEND() == file.GetSize(),
            "text file did not reopen normally");
    auto *tree = file.Get<TTree>("labels");
    require(tree && tree->GetEntries() == 4 && tree->GetListOfBranches()->GetEntriesFast() == 1,
            "text tree schema or extent differs");
    char label[16] = {};
    require(dynamic_cast<TLeafC *>(tree->GetLeaf("label")) && tree->SetBranchAddress("label", label) == 0,
            "bind mapped strings");
    for (int entry = 0; entry < 4; ++entry) {
        require(tree->GetEntry(entry) >= 0 && std::string(label) == (entry % 2 ? "plain" : ""),
                "mapped text differs");
    }
    tree->ResetBranchAddresses();
}

int main(int argc, char **argv) {
    require(argc == 3 && std::string(gROOT->GetVersion()) == "6.40.04", "pinned ROOT required");
    if (std::string(argv[1]) == "generate") generate(argv[2]);
    else if (std::string(argv[1]) == "verify-output") verify_output(argv[2]);
    else if (std::string(argv[1]) == "verify-converted") verify_converted(argv[2]);
    else if (std::string(argv[1]) == "verify-text") verify_text(argv[2]);
    else verify(argv[2]);
}
