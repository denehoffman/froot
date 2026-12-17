#ifndef FROOT_EXTERNAL_RECORD_H
#define FROOT_EXTERNAL_RECORD_H

#include <TObject.h>
#include <TVector3.h>

class ExternalRecord : public TObject {
public:
    int id = 0;
    double energy = 0;
    TVector3 momentum;

    ClassDefOverride(ExternalRecord, FROOT_RECORD_VERSION);
};

#endif
