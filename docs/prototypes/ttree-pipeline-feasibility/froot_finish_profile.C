#include <TFile.h>
#include <TTree.h>
#include <TBranch.h>
#include <TClass.h>
#include <TKey.h>
#include <TDataMember.h>
#include <fstream>
#include <iostream>
#include <vector>
#include <cstdint>
#include <string>
template<class V> void put(TObject* obj,const char* field,V value) {
 auto off=obj->IsA()->GetDataMember(field)->GetOffset();
 *reinterpret_cast<V*>(reinterpret_cast<char*>(obj)+off)=value;
}
void froot_finish_profile(const char* output_dir="/tmp") {
 std::string base=std::string(output_dir)+"/froot-finish-profile";
 TFile f((base+".root?reproducible").c_str(),"RECREATE","",0);
 TTree t("events","fixed primitive Rust finish profile");
 double x=0; int y=0;
 auto bx=t.Branch("x",&x,"x/D"); auto by=t.Branch("y",&y,"y/I");
 auto fields={"fEntryNumber","fEntries","fTotBytes","fZipBytes"};
 std::ofstream m(base+".markers");
 int n=1;
 for(auto b:{bx,by}) {
  b->ExpandBasketArrays();
  while(b->GetMaxBaskets()<128) b->ExpandBasketArrays();
  b->GetListOfBaskets()->Expand(128);
  put<Int_t>(b,"fWriteBasket",127);
  for(auto field:fields){ long long marker=0x1122334400000000LL+n++; put<Long64_t>(b,field,marker); m<<b->GetName()<<"."<<field<<" 8 "<<marker<<"\n"; }
  for(int i=0;i<128;i++) {
   b->GetBasketBytes()[i]=0x33440000+(b==bx?0:256)+i;
   b->GetBasketEntry()[i]=0x2233445500000000LL+(b==bx?0:256)+i;
   auto seek=*reinterpret_cast<Long64_t**>(reinterpret_cast<char*>(b)+b->IsA()->GetDataMember("fBasketSeek")->GetOffset());
   seek[i]=0x3344556600000000LL+(b==bx?0:256)+i;
  }
  m<<b->GetName()<<".fBasketBytes 4 "<<b->GetBasketBytes()[0]<<"\n";
  m<<b->GetName()<<".fBasketEntry 8 "<<b->GetBasketEntry()[0]<<"\n";
  m<<b->GetName()<<".fBasketSeek 8 "<<b->GetBasketSeek(0)<<"\n";
 }
 for(auto field:{"fEntries","fTotBytes","fZipBytes","fSavedBytes"}){long long marker=0x1122334400000000LL+n++;put<Long64_t>(&t,field,marker);m<<"tree."<<field<<" 8 "<<marker<<"\n";}
 t.Write();
 auto key=f.GetKey("events");
 m<<"tree_key "<<key->GetSeekKey()<<" "<<key->GetKeylen()<<" "<<key->GetNbytes()<<"\n";
 f.Close();
}
