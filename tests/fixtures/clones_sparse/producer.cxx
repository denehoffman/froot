#include <TFile.h>
#include <TTree.h>
#include <TClonesArray.h>
#include <TLorentzVector.h>
#include <TVector3.h>
#include <TKey.h>
#include <TROOT.h>
#include <fstream>
#include <stdexcept>
#include <string>

struct Array : TClonesArray {
    explicit Array(const char *name):TClonesArray(name,100) {}
    void lower(int bound) { fLowerBound=bound; }
};
constexpr int extents[]={0,3,4,8,4,5,2,6,0};
constexpr unsigned masks[]={0,7,5,5,10,0,3,1,0};
void checked(bool ok,int line){if(!ok)throw std::runtime_error("sparse clones readback differs at line "+std::to_string(line));}
#define check(value) checked((value),__LINE__)
void fill(Array &array,bool p4,int event) {
    array.lower(0);array.Clear("C");array.BypassStreamer(false);
    array.SetName(event%2?"sparse-\xff-name":"sparse-even");
    array.SetUniqueID(70+event);array.SetBit(1u<<9);
    for(int j=0;j<extents[event];++j) if(masks[event]&(1u<<j)) {
        double x=event*100+j+0.25;TObject *value;
        if(p4) value=new(array[j]) TLorentzVector(x,-x,x+0.5,x+10.);
        else value=new(array[j]) TVector3(x,-x,x+0.5);
        value->SetUniqueID(event*1000+j);
    }
    array.SetLast(extents[event]-1);array.lower(-3);
}
void verify(TClonesArray &array,bool p4,int event) {
    check(array.IsA()->GetClassVersion()==4 && array.GetClass()->GetClassVersion()==(p4?4:3));
    check(array.GetEntriesFast()==extents[event] && array.LowerBound()==-3 && !array.CanBypassStreamer());
    check(array.GetUniqueID()==70u+event && array.TestBits(~UInt_t(TObject::kIsOnHeap|TObject::kNotDeleted))==(1u<<9));
    check(std::string(array.GetName())==(event%2?"sparse-\xff-name":"sparse-even"));
    int occupied=0;
    for(int j=0;j<extents[event];++j) {
        auto value=array.At(j-3);bool present=masks[event]&(1u<<j);check(bool(value)==present);
        if(!present)continue;
        ++occupied;check(value->GetUniqueID()==event*1000u+j);double x=event*100+j+0.25;
        if(p4){auto p=dynamic_cast<TLorentzVector*>(value);check(p && p->X()==x && p->Y()==-x && p->Z()==x+0.5 && p->E()==x+10.);}
        else {auto p=dynamic_cast<TVector3*>(value);check(p && p->X()==x && p->Y()==-x && p->Z()==x+0.5);}
    }
    check(array.GetEntries()==occupied);
}
int main(int argc,char **argv) {
    check(argc==2 && std::string(gROOT->GetVersion())=="6.40.04");
    if(std::string(argv[1])=="generate") {
        TFile file("sparse.root","RECREATE","sparse objectwise clones",0);
        Array p("TLorentzVector"),v("TVector3");
        fill(p,true,3);fill(v,false,4);
        file.WriteObject(static_cast<TClonesArray*>(&p),"p4s");file.WriteObject(static_cast<TClonesArray*>(&v),"v3s");
        fill(p,true,5);file.WriteObject(static_cast<TClonesArray*>(&p),"holes");
        fill(p,true,0);file.WriteObject(static_cast<TClonesArray*>(&p),"empty");
        fill(p,true,1);file.WriteObject(static_cast<TClonesArray*>(&p),"dense");
        TTree tree("events","sparse objectwise collections");TClonesArray *pp=&p,*vp=&v;
        tree.Branch("p4s","TClonesArray",&pp,1024,0);tree.Branch("v3s","TClonesArray",&vp,1024,0);
        for(int i=0;i<9;++i){fill(p,true,i);fill(v,false,i);check(tree.Fill()>0);if((i+1)%3==0)tree.FlushBaskets();}
        tree.Write();file.Close();
    }
    TFile file("sparse.root","READ");check(!file.IsZombie()&&!file.TestBit(TFile::kRecovered)&&file.GetEND()==file.GetSize());
    verify(*file.Get<TClonesArray>("p4s"),true,3);verify(*file.Get<TClonesArray>("v3s"),false,4);
    verify(*file.Get<TClonesArray>("holes"),true,5);verify(*file.Get<TClonesArray>("empty"),true,0);
    verify(*file.Get<TClonesArray>("dense"),true,1);
    auto tree=file.Get<TTree>("events");check(tree && tree->GetEntries()==9);
    // Auto-delete gives every event fresh state, including holes after dense events.
    TClonesArray *p=nullptr,*v=nullptr;tree->SetBranchAddress("p4s",&p);tree->SetBranchAddress("v3s",&v);
    tree->GetBranch("p4s")->SetAutoDelete(true);tree->GetBranch("v3s")->SetAutoDelete(true);
    for(int i=0;i<9;++i){check(tree->GetEntry(i)>0);verify(*p,true,i);verify(*v,false,i);}
    tree->ResetBranchAddresses();delete p;delete v;
    std::ofstream inventory("inventory.json");inventory<<"{\"standalone\":[";
    bool first=true;for(auto name:{"p4s","v3s","holes","empty","dense"}) {auto key=file.GetKey(name);if(!first)inventory<<',';first=false;inventory<<"{\"name\":\""<<name<<"\",\"offset\":"<<key->GetSeekKey()<<",\"key_bytes\":"<<key->GetKeylen()<<",\"object_bytes\":"<<key->GetObjlen()<<'}';}
    inventory<<"],\"tree_offset\":"<<file.GetKey("events")->GetSeekKey()<<",\"branches\":[";first=true;
    for(auto name:{"p4s","v3s"}){auto branch=tree->GetBranch(name);check(std::string(branch->ClassName())=="TBranchObject");if(!first)inventory<<',';first=false;inventory<<"{\"name\":\""<<name<<"\",\"class\":\"TBranchObject\",\"baskets\":[";for(int i=0;i<branch->GetWriteBasket();++i){if(i)inventory<<',';inventory<<"{\"offset\":"<<branch->GetBasketSeek(i)<<",\"bytes\":"<<branch->GetBasketBytes()[i]<<",\"start\":"<<branch->GetBasketEntry()[i]<<",\"end\":"<<branch->GetBasketEntry()[i+1]<<'}';}inventory<<"]}";}
    inventory<<"]}\n";
}
