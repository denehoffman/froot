#include <stdexcept>
#include <string>

#include "TFile.h"
#include "TList.h"
#include "TMap.h"
#include "TObjArray.h"
#include "TObjString.h"
#include "TObject.h"

namespace {

TObject* map_value(TMap* map, const char* key_text) {
  TIter next(map);
  while (TObject* key = next()) {
    auto* key_string = dynamic_cast<TObjString*>(key);
    if (key_string && std::string(key_string->GetString().Data()) == key_text) {
      return map->GetValue(key);
    }
  }
  return nullptr;
}

void require(bool condition, const char* message) {
  if (!condition) {
    throw std::runtime_error(message);
  }
}

}  // namespace

void validate_written_collections(const char* path) {
  TFile file(path, "READ");
  require(!file.IsZombie(), "failed to open file");

  auto* greeting = dynamic_cast<TObjString*>(file.Get("hello world"));
  require(greeting != nullptr, "missing greeting");
  require(std::string(greeting->GetString().Data()) == "hello world", "wrong greeting value");

  auto* labels = dynamic_cast<TList*>(file.Get("labels"));
  require(labels != nullptr, "missing labels");
  require(labels->GetSize() == 2, "wrong labels size");
  require(
      std::string(dynamic_cast<TObjString*>(labels->At(0))->GetString().Data()) == "alpha",
      "wrong labels[0]");
  require(
      std::string(dynamic_cast<TObjString*>(labels->At(1))->GetString().Data()) == "beta",
      "wrong labels[1]");

  auto* mapping = dynamic_cast<TMap*>(file.Get("mapping"));
  require(mapping != nullptr, "missing mapping");
  require(mapping->GetSize() == 2, "wrong mapping size");
  auto* left = dynamic_cast<TObjString*>(map_value(mapping, "left"));
  require(left != nullptr, "missing left mapping");
  require(std::string(left->GetString().Data()) == "right", "wrong left mapping");
  auto* up = dynamic_cast<TList*>(map_value(mapping, "up"));
  require(up != nullptr, "missing up mapping");
  require(up->GetSize() == 2, "wrong up mapping size");
  require(
      std::string(dynamic_cast<TObjString*>(up->At(0))->GetString().Data()) == "north",
      "wrong up[0]");
  require(
      std::string(dynamic_cast<TObjString*>(up->At(1))->GetString().Data()) == "east",
      "wrong up[1]");

  auto* items = dynamic_cast<TObjArray*>(file.Get("items"));
  require(items != nullptr, "missing items");
  require(items->GetLast() == 2, "wrong items size");
  require(
      std::string(dynamic_cast<TObjString*>(items->At(0))->GetString().Data()) == "first",
      "wrong items[0]");
  require(items->At(1) == nullptr, "items[1] should be null");
  auto* embedded = dynamic_cast<TList*>(items->At(2));
  require(embedded != nullptr, "missing embedded list");
  require(embedded->GetSize() == 1, "wrong embedded size");
  require(
      std::string(dynamic_cast<TObjString*>(embedded->At(0))->GetString().Data()) == "item",
      "wrong embedded[0]");
}
