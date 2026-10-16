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
constexpr int lengths[]={0,3,1,5,0,2,4,1,0};
void fill(TClonesArray &array,bool p4,int event,int count) {
    static_cast<Array&>(array).lower(0);
    array.Clear("C");array.BypassStreamer(false);array.SetName(event%2?"dense-\xff-name":"empty-dense");
    array.SetUniqueID(50+event);array.SetBit(1u<<8);
    for(int j=0;j<count;++j) {
        double x=event*100+j+0.25;
        TObject *value;
        if(p4) value=new(array[j]) TLorentzVector(x,-x,x+0.5,x+10.);
        else value=new(array[j]) TVector3(x,-x,x+0.5);
        value->SetUniqueID(event*1000+j);
    }
    static_cast<Array&>(array).lower(-3);
}
void checked(bool ok,int line){if(!ok)throw std::runtime_error("dense clones readback differs at line "+std::to_string(line));}
#define check(value) checked((value),__LINE__)
void verify(TClonesArray &array,bool p4,int event,int count) {
    check(array.IsA()->GetClassVersion()==4 && array.GetClass()->GetClassVersion()==(p4?4:3));
    check(array.GetEntriesFast()==count && array.GetEntries()==count && array.LowerBound()==-3 && !array.CanBypassStreamer());
    check(array.GetUniqueID()==50u+event && array.TestBits(~UInt_t(TObject::kIsOnHeap|TObject::kNotDeleted))==(1u<<8));
    check(std::string(array.GetName())==(event%2?"dense-\xff-name":"empty-dense"));
    for(int j=0;j<count;++j){auto value=array.At(j-3);check(value && value->GetUniqueID()==event*1000u+j);
        double x=event*100+j+0.25;
        if(p4){auto p=dynamic_cast<TLorentzVector*>(value);check(p && p->X()==x && p->Y()==-x && p->Z()==x+0.5 && p->E()==x+10.);}
        else {auto p=dynamic_cast<TVector3*>(value);check(p && p->X()==x && p->Y()==-x && p->Z()==x+0.5);}
    }
}
int main(int argc,char **argv) {
    check(argc==2 && std::string(gROOT->GetVersion())=="6.40.04");
    if(std::string(argv[1])=="generate") {
        TFile file("dense.root","RECREATE","dense objectwise clones",0);
        Array p("TLorentzVector"),v("TVector3");fill(p,true,1,4);fill(v,false,1,4);
        file.WriteObject(static_cast<TClonesArray*>(&p),"p4s");file.WriteObject(static_cast<TClonesArray*>(&v),"v3s");
        TTree tree("events","dense objectwise collections");TClonesArray *pp=&p,*vp=&v;
        tree.Branch("p4s","TClonesArray",&pp,1024,0);tree.Branch("v3s","TClonesArray",&vp,1024,0);
        for(int i=0;i<9;++i){fill(p,true,i,lengths[i]);fill(v,false,i,lengths[i]);check(tree.Fill()>0);if((i+1)%3==0)tree.FlushBaskets();}
        tree.Write();file.Close();
    }
    TFile file("dense.root","READ");check(!file.IsZombie()&&!file.TestBit(TFile::kRecovered)&&file.GetEND()==file.GetSize());
    verify(*file.Get<TClonesArray>("p4s"),true,1,4);verify(*file.Get<TClonesArray>("v3s"),false,1,4);
    auto tree=file.Get<TTree>("events");check(tree && tree->GetEntries()==9);
    TClonesArray *p=nullptr,*v=nullptr;tree->SetBranchAddress("p4s",&p);tree->SetBranchAddress("v3s",&v);
    for(int i=0;i<9;++i){check(tree->GetEntry(i)>0);verify(*p,true,i,lengths[i]);verify(*v,false,i,lengths[i]);}
    tree->ResetBranchAddresses();delete p;delete v;
    std::ofstream inventory("inventory.json");inventory<<"{\"standalone\":[";
    bool first=true;for(auto name:{"p4s","v3s"}) {auto key=file.GetKey(name);if(!first)inventory<<',';first=false;inventory<<"{\"name\":\""<<name<<"\",\"offset\":"<<key->GetSeekKey()<<",\"key_bytes\":"<<key->GetKeylen()<<",\"object_bytes\":"<<key->GetObjlen()<<'}';}
    inventory<<"],\"tree_offset\":"<<file.GetKey("events")->GetSeekKey()<<",\"branches\":[";first=true;
    for(auto name:{"p4s","v3s"}){auto branch=tree->GetBranch(name);check(std::string(branch->ClassName())=="TBranchObject");if(!first)inventory<<',';first=false;inventory<<"{\"name\":\""<<name<<"\",\"class\":\"TBranchObject\",\"baskets\":[";for(int i=0;i<branch->GetWriteBasket();++i){if(i)inventory<<',';inventory<<"{\"offset\":"<<branch->GetBasketSeek(i)<<",\"bytes\":"<<branch->GetBasketBytes()[i]<<",\"start\":"<<branch->GetBasketEntry()[i]<<",\"end\":"<<branch->GetBasketEntry()[i+1]<<'}';}inventory<<"]}";}
    inventory<<"]}\n";
}
