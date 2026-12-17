// Independent pinned producer/readback; never linked into the Rust runtime.
#include <TFile.h>
#include <TTree.h>
#include <TBranch.h>
#include <TKey.h>
#include <TLorentzVector.h>
#include <TVector3.h>
#include <TROOT.h>
#include <fstream>
#include <stdexcept>
#include <string>

void generate(bool empty) {
    TFile file(empty ? "empty.root" : "events.root", "RECREATE", "unsplit physics", 0);
    TTree tree("events", "unsplit physics events");
    TLorentzVector p; TVector3 v; auto pp=&p; auto vp=&v; int number=0;
    tree.Branch("p4", "TLorentzVector", &pp, 512, 0);
    tree.Branch("v3", "TVector3", &vp, 512, 0);
    tree.Branch("number", &number, "number/I", 128);
    for(int i=0; !empty && i<19; ++i) {
        p.SetPxPyPzE(i+0.25, -i-0.5, i+0.75, i+10.5); p.SetUniqueID(17+i);
        v.SetXYZ(-i-0.25, i+0.5, -i-0.75); v.SetUniqueID(23+i); number=i;
        if(tree.Fill()<=0)throw std::runtime_error("Fill failed");
        if((i+1)%7==0)tree.FlushBaskets();
    }
    tree.Write(); file.Close();
}
void verify(bool empty, std::ostream &out) {
    const char *path=empty ? "empty.root" : "events.root";
    TFile file(path, "READ");
    if(file.IsZombie() || file.TestBit(TFile::kRecovered) || file.GetEND()!=file.GetSize())throw std::runtime_error("not finalized");
    auto tree=file.Get<TTree>("events");
    if(!tree || tree->GetEntries()!=(empty?0:19))throw std::runtime_error("tree entry count");
    TLorentzVector *p=nullptr; TVector3 *v=nullptr; int number=0;
    tree->SetBranchAddress("p4",&p);tree->SetBranchAddress("v3",&v);tree->SetBranchAddress("number",&number);
    for(int i=0;i<tree->GetEntries();++i) {
        if(tree->GetEntry(i)<=0 || !p || !v || number!=i || p->X()!=i+0.25 || p->Y()!=-i-0.5 || p->Z()!=i+0.75 || p->E()!=i+10.5 || p->GetUniqueID()!=17+i || p->TestBit(TObject::kIsReferenced) || v->X()!=-i-0.25 || v->Y()!=i+0.5 || v->Z()!=-i-0.75 || v->GetUniqueID()!=23+i || v->TestBit(TObject::kIsReferenced))throw std::runtime_error("physics member differs");
    }
    auto key=file.GetKey("events");
    if(key->GetObjlen()!=key->GetNbytes()-key->GetKeylen())throw std::runtime_error("compressed tree");
    out<<"{\"path\":\""<<path<<"\",\"entries\":"<<tree->GetEntries()<<",\"tree_offset\":"<<key->GetSeekKey()<<",\"tree_key_bytes\":"<<key->GetKeylen()<<",\"branches\":[";
    bool first=true;
    for(auto name:{"p4","v3","number"}){
        auto branch=tree->GetBranch(name);if(!first)out<<',';first=false;
        out<<"{\"name\":\""<<name<<"\",\"class\":\""<<branch->ClassName()<<"\",\"class_version\":"<<branch->IsA()->GetClassVersion()<<",\"baskets\":[";
        for(int i=0;i<branch->GetWriteBasket();++i){if(i)out<<',';out<<"{\"offset\":"<<branch->GetBasketSeek(i)<<",\"bytes\":"<<branch->GetBasketBytes()[i]<<",\"start\":"<<branch->GetBasketEntry()[i]<<",\"end\":"<<branch->GetBasketEntry()[i+1]<<'}';}
        out<<"]}";
    }
    out<<"]}";
    tree->ResetBranchAddresses(); delete p; delete v;
}
int main(int argc,char **argv){
    if(argc!=2 || std::string(gROOT->GetVersion())!="6.40.04")throw std::runtime_error("ROOT 6.40.04 and generate|verify required");
    bool create=std::string(argv[1])=="generate";
    std::ofstream out("inventory.json");out<<'[';
    for(bool empty:{false,true}){if(empty)out<<',';if(create)generate(empty);verify(empty,out);}out<<"]\n";
}
