#include <TFile.h>
#include <TTree.h>
#include <TBranch.h>
#include <TBasket.h>
#include <iostream>
void froot_finish_basket_oracle(){
 TFile f("/tmp/froot-finish-basket-oracle.root?reproducible","RECREATE","",0);
 TTree t("events","fixed primitive Rust finish profile"); double x; int y;
 auto bx=t.Branch("x",&x,"x/D");auto by=t.Branch("y",&y,"y/I");
 for(int i=0;i<3;i++){x=i+0.5;y=i+10;t.Fill();}
 t.FlushBaskets();t.Write();
 for(auto b:{bx,by}) {auto k=b->GetBasket(0);std::cout<<b->GetName()<<" seek="<<b->GetBasketSeek(0)<<" keylen="<<k->GetKeylen()<<" nbytes="<<k->GetNbytes()<<" objlen="<<k->GetObjlen()<<" bufsize="<<k->GetBufferSize()<<" nevbuf="<<k->GetNevBuf()<<" nevbufsize="<<k->GetNevBufSize()<<" last="<<k->GetLast()<<"\n";}
 f.Close();
}
