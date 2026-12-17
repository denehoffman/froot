// Independent pinned ROOT producer and readback oracle; never part of runtime.
#include <TFile.h>
#include <TKey.h>
#include <TList.h>
#include <TStreamerInfo.h>
#include <TStreamerElement.h>
#include <TObjArray.h>
#include <TLorentzVector.h>
#include <TVector3.h>
#include <TROOT.h>
#include <cmath>
#include <fstream>
#include <stdexcept>
#include <string>

int main(int argc, char **argv) {
    if (argc != 2 || std::string(gROOT->GetVersion()) != "6.40.04")
        throw std::runtime_error("ROOT 6.40.04 and generate|verify required");
    if (std::string(argv[1]) == "generate") {
        TFile file("physics.root", "RECREATE", "standalone physics objects", 0);
        TLorentzVector p(1.25, -2.5, 3.75, 10.5); p.SetUniqueID(17);
        TVector3 v(-0., 2., -3.); v.SetUniqueID(23);
        file.WriteObject(&p, "p4"); file.WriteObject(&v, "v3"); file.Close();
    }
    TFile file("physics.root", "READ");
    if (file.IsZombie() || file.TestBit(TFile::kRecovered) || file.GetEND() != file.GetSize())
        throw std::runtime_error("not finalized");
    auto p=file.Get<TLorentzVector>("p4"); auto v=file.Get<TVector3>("v3");
    if (!p || !v || p->X()!=1.25 || p->Y()!=-2.5 || p->Z()!=3.75 || p->E()!=10.5 ||
        p->GetUniqueID()!=17 || !std::signbit(v->X()) || v->Y()!=2. || v->Z()!=-3. || v->GetUniqueID()!=23)
        throw std::runtime_error("value readback differs");
    std::ofstream out("inventory.json");
    out << "{\"keys\":[";
    bool first=true;
    for (auto name:{"p4", "v3"}) {
        if (!first) out<<','; first=false;
        auto key=file.GetKey(name);
        if (key->GetObjlen()!=key->GetNbytes()-key->GetKeylen()) throw std::runtime_error("compressed object");
        out<<"{\"name\":\""<<name<<"\",\"class\":\""<<key->GetClassName()<<"\",\"offset\":"<<key->GetSeekKey()
           <<",\"key_bytes\":"<<key->GetKeylen()<<",\"object_bytes\":"<<key->GetObjlen()<<'}';
    }
    out<<"],\"classes\":["; first=true;
    TIter next(file.GetStreamerInfoList());
    while(auto info=dynamic_cast<TStreamerInfo*>(next())) {
        if(!first)out<<',';first=false;
        out<<"{\"name\":\""<<info->GetName()<<"\",\"version\":"<<info->GetClassVersion()<<",\"checksum\":"<<info->GetCheckSum()<<",\"members\":[";
        for(int i=0;i<info->GetElements()->GetEntries();++i){
            if(i)out<<',';
            auto el=static_cast<TStreamerElement*>(info->GetElements()->At(i));
            out<<"{\"name\":\""<<el->GetName()<<"\",\"kind\":\""<<el->ClassName()<<"\",\"type_name\":\""<<el->GetTypeName()<<"\",\"type_code\":"<<el->GetType();
            if(auto base=dynamic_cast<TStreamerBase*>(el))out<<",\"base_version\":"<<base->GetBaseVersion()<<",\"base_checksum\":"<<base->GetBaseCheckSum();
            out<<",\"max_index\":[";
            for(int j=0;j<5;++j){if(j)out<<',';out<<static_cast<unsigned>(el->GetMaxIndex(j));}out<<']';
            out<<'}';
        }
        out<<"]}";
    }
    out<<"]}\n";
}
