// Independent pinned ROOT reads freshly encoded Rust output, never producer templates.
#include <TFile.h>
#include <TTree.h>
#include <TBranch.h>
#include <TKey.h>
#include <TList.h>
#include <TStreamerInfo.h>
#include <TLorentzVector.h>
#include <TVector3.h>
#include <TROOT.h>
#include <cmath>
#include <stdexcept>
#include <string>
void check(bool condition) { if(!condition) throw std::runtime_error("physics output readback differs"); }
constexpr UInt_t persistedMask = ~UInt_t(TObject::kIsOnHeap | TObject::kNotDeleted);
int main(int argc,char **argv) {
    check(argc==6 && std::string(gROOT->GetVersion())=="6.40.04");
    TFile file(argv[1],"READ");
    check(!file.IsZombie() && !file.TestBit(TFile::kRecovered) && file.GetEND()==file.GetSize() && file.GetSeekFree()>0 && file.GetNbytesFree()>0);
    bool object=std::string(argv[2])=="object", p4=std::string(argv[3])=="p4";
    const char *name=p4?"p4":"v3", *class_name=p4?"TLorentzVector":"TVector3";
    auto info=dynamic_cast<TStreamerInfo*>(file.GetStreamerInfoList()->FindObject(class_name));
    check(info && info->GetClassVersion()==(p4?4:3) && info->GetCheckSum()==(p4?0xe3dec1a1u:0xabb6be1eu));
    auto base=dynamic_cast<TStreamerInfo*>(file.GetStreamerInfoList()->FindObject("TObject"));
    check(base && base->GetClassVersion()==1 && base->GetCheckSum()==0x901bc02d);
    auto vector_info=dynamic_cast<TStreamerInfo*>(file.GetStreamerInfoList()->FindObject("TVector3"));
    check(vector_info && vector_info->GetClassVersion()==3 && vector_info->GetCheckSum()==0xabb6be1e);
    if(object) {
        check(std::string(file.GetKey(name)->GetClassName())==class_name && file.GetListOfKeys()->GetSize()==1);
        if(p4) { auto p=file.Get<TLorentzVector>(name);check(p && p->X()==1.25 && p->Y()==-2.5 && p->Z()==3.75 && p->E()==10.5 && p->GetUniqueID()==17 && p->TestBits(persistedMask)==0 && p->Vect().GetUniqueID()==0 && p->Vect().TestBits(persistedMask)==0); }
        else { auto v=file.Get<TVector3>(name);check(v && v->X()==0. && std::signbit(v->X()) && v->Y()==2. && v->Z()==-3. && v->GetUniqueID()==23 && v->TestBits(persistedMask)==0); }
    } else {
        auto tree=file.Get<TTree>("events");int count=std::stoi(argv[4]);
        check(tree && tree->GetEntries()==count && tree->GetListOfBranches()->GetEntries()==1);
        auto branch=tree->GetBranch(name);
        check(branch && std::string(branch->ClassName())=="TBranchObject" && branch->GetEntries()==count && branch->GetSplitLevel()==0);
        TLorentzVector *p=nullptr;TVector3 *v=nullptr;
        if(p4) tree->SetBranchAddress(name,&p);else tree->SetBranchAddress(name,&v);
        for(int i=0;i<count;++i) {
            check(tree->GetEntry(i)>0);
            if(p4) check(p && p->X()==i+0.25 && p->Y()==-i-0.5 && p->Z()==i+0.75 && p->E()==i+10.5 && p->GetUniqueID()==17u+i && p->TestBits(persistedMask)==0 && p->Vect().GetUniqueID()==0 && p->Vect().TestBits(persistedMask)==0);
            else check(v && v->X()==-i-0.25 && v->Y()==i+0.5 && v->Z()==-i-0.75 && v->GetUniqueID()==23u+i && v->TestBits(persistedMask)==0);
        }
        tree->ResetBranchAddresses();delete p;delete v;
    }
}
