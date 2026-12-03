#ifndef FROOT_CONVENTIONAL_RECORDS_H
#define FROOT_CONVENTIONAL_RECORDS_H

#include <TObject.h>

class RunBase : public TObject {
public:
    Int_t run = 0;
    ClassDefOverride(RunBase, 2);
};

class HitPoint : public TObject {
public:
    UInt_t channel = 0;
    Double_t x = 0;
    ClassDefOverride(HitPoint, 3);
};

class RunEvent : public RunBase {
public:
    Int_t ordinal = 0;
    Double_t energy = 0;
    HitPoint point;
    ClassDefOverride(RunEvent, 1);
};

class FloatRecord : public TObject {
public:
    Float_t value = 0;
    ClassDefOverride(FloatRecord, 1);
};

#endif
