#include <ROOT/RNTupleDescriptor.hxx>
#include <ROOT/RNTupleModel.hxx>
#include <ROOT/RNTupleReader.hxx>
#include <ROOT/RNTupleSerialize.hxx>
#include <ROOT/RNTupleWriter.hxx>
#include <TFile.h>

#include <array>
#include <bit>
#include <cstdint>
#include <iostream>
#include <limits>
#include <source_location>
#include <stdexcept>
#include <string>
#include <tuple>
#include <type_traits>
#include <utility>

constexpr unsigned entries = 63;
using Matrix = std::array<std::array<std::int16_t, 3>, 2>;
using Flags = std::array<bool, 5>;
using Pair = std::pair<std::int32_t, float>;
using Type = ROOT::ENTupleColumnType;

template <typename T> struct Field {
   using Value = T;
   const char *name;
   Type type;
   unsigned code;
};

constexpr auto scalars = std::tuple{
   Field<bool>{"flag", Type::kBit, 0x00},
   Field<std::int8_t>{"i8", Type::kInt8, 0x03},
   Field<std::uint8_t>{"u8", Type::kUInt8, 0x04},
   Field<std::int16_t>{"i16", Type::kSplitInt16, 0x11},
   Field<std::uint16_t>{"u16", Type::kSplitUInt16, 0x12},
   Field<std::int32_t>{"i32", Type::kSplitInt32, 0x13},
   Field<std::uint32_t>{"u32", Type::kSplitUInt32, 0x14},
   Field<std::int64_t>{"i64", Type::kSplitInt64, 0x15},
   Field<std::uint64_t>{"u64", Type::kSplitUInt64, 0x16},
   Field<float>{"f32", Type::kSplitReal32, 0x18},
   Field<double>{"f64", Type::kSplitReal64, 0x19},
};

void require(bool condition, std::source_location where = std::source_location::current())
{
   if (!condition)
      throw std::runtime_error("unexpected RNTuple split fixture at line " + std::to_string(where.line()));
}

template <typename T> T value(unsigned entry)
{
   const auto i = entry % 8;
   if constexpr (std::is_same_v<T, bool>) {
      return (entry % 11) < 4;
   } else if constexpr (std::is_same_v<T, float>) {
      constexpr std::uint32_t bits[]{0x80000000, 0xffc01234, 0x7f800000, 0xff800000,
                                     0x00000001, 0x00000000, 0xbc3d9021, 0x7fc05678};
      return std::bit_cast<float>(bits[i]);
   } else if constexpr (std::is_same_v<T, double>) {
      constexpr std::uint64_t bits[]{0x8000000000000000, 0xfff8000000001234, 0x7ff0000000000000,
                                      0xfff0000000000000, 1, 0, 0xbfa3f05a00000053, 0x7ff8000000005678};
      return std::bit_cast<double>(bits[i]);
   } else if constexpr (std::is_signed_v<T>) {
      constexpr T min = std::numeric_limits<T>::min(), max = std::numeric_limits<T>::max();
      constexpr T cases[]{min, max, 0, -1, T(min + 7), 1, T(max / 3), T(-max / 7)};
      return cases[i];
   } else {
      constexpr T max = std::numeric_limits<T>::max();
      constexpr T cases[]{0, max, 1, T(max - 7), 11, 93, T(max / 3), T(max / 7)};
      return cases[i];
   }
}

template <typename T> bool same(T a, T b)
{
   if constexpr (std::is_same_v<T, float>)
      return std::bit_cast<std::uint32_t>(a) == std::bit_cast<std::uint32_t>(b);
   else if constexpr (std::is_same_v<T, double>)
      return std::bit_cast<std::uint64_t>(a) == std::bit_cast<std::uint64_t>(b);
   else
      return a == b;
}

void generate(const char *path, bool compressed)
{
   TFile file((std::string(path) + "?reproducible=split.root").c_str(), "RECREATE");
   require(!file.IsZombie());
   file.SetCompressionSettings(0);
   auto model = ROOT::RNTupleModel::Create();
   auto handles = std::apply([&](auto... field) {
      return std::tuple{model->MakeField<typename decltype(field)::Value>(field.name)...};
   }, scalars);
   auto matrix = model->MakeField<Matrix>("matrix");
   auto flags = model->MakeField<Flags>("flags");
   auto pair = model->MakeField<Pair>("pair");
   if (!compressed) {
      std::apply([&](auto... field) {
         (model->GetMutableField(field.name).SetColumnRepresentatives({{field.type}}), ...);
      }, scalars);
      model->GetMutableField("matrix._0._0").SetColumnRepresentatives({{Type::kSplitInt16}});
      model->GetMutableField("pair._0").SetColumnRepresentatives({{Type::kSplitInt32}});
      model->GetMutableField("pair._1").SetColumnRepresentatives({{Type::kSplitReal32}});
   }
   ROOT::RNTupleWriteOptions options;
   options.SetCompression(compressed ? 101 : 0);
   options.SetInitialUnzippedPageSize(compressed ? 256 : 16);
   options.SetMaxUnzippedPageSize(compressed ? 256 : 16);
   options.SetEnableSamePageMerging(false);
   auto writer = ROOT::RNTupleWriter::Append(std::move(model), "events", file, options);
   for (unsigned i = 0; i < entries; ++i) {
      std::apply([&](auto &...handle) {
         ((*handle = value<typename std::decay_t<decltype(handle)>::element_type>(i)), ...);
      }, handles);
      for (unsigned j = 0; j < 2; ++j)
         for (unsigned k = 0; k < 3; ++k)
            (*matrix)[j][k] = value<std::int16_t>(i * 6 + j * 3 + k);
      for (unsigned j = 0; j < 5; ++j)
         (*flags)[j] = value<bool>(i * 5 + j);
      *pair = {value<std::int32_t>(i + 3), value<float>(i + 5)};
      writer->Fill();
      if (i == 33)
         writer->CommitCluster(true);
   }
}

template <typename T>
void check_field(ROOT::RNTupleReader &reader, Field<T> field)
{
   auto view = reader.GetView<T>(field.name);
   for (auto entry : reader.GetEntryRange())
      require(same(view(entry), value<T>(entry)));
}

void inspect(const char *path, bool compressed)
{
   auto reader = ROOT::RNTupleReader::Open("events", path);
   require(reader->GetNEntries() == entries);
   std::apply([&](auto... field) { (check_field(*reader, field), ...); }, scalars);
   auto matrix = reader->GetView<Matrix>("matrix");
   auto flags = reader->GetView<Flags>("flags");
   auto pair = reader->GetView<Pair>("pair");
   for (auto i : reader->GetEntryRange()) {
      for (unsigned j = 0; j < 2; ++j)
         for (unsigned k = 0; k < 3; ++k)
            require(matrix(i)[j][k] == value<std::int16_t>(i * 6 + j * 3 + k));
      for (unsigned j = 0; j < 5; ++j)
         require(flags(i)[j] == value<bool>(i * 5 + j));
      require(same(pair(i).first, value<std::int32_t>(i + 3)) && same(pair(i).second, value<float>(i + 5)));
   }
   const auto &desc = reader->GetDescriptor();
   require(desc.GetNPhysicalColumns() == 15 && desc.GetNClusters() == 2);
   unsigned id = 0;
   auto check_column = [&](const char *name, unsigned expected) {
      auto &column = desc.GetColumnDescriptor(id++);
      unsigned char bytes[2];
      ROOT::Internal::RNTupleSerializer::SerializeColumnType(column.GetType(), bytes).Unwrap();
      const auto code = bytes[0] | unsigned(bytes[1]) << 8;
      require(code == expected);
      std::cout << "column " << name << ' ' << column.GetFieldId() << ' '
                << code << ' ' << column.GetBitsOnStorage() << '\n';
   };
   std::apply([&](auto... field) { (check_column(field.name, field.code), ...); }, scalars);
   check_column("matrix", 0x11);
   check_column("flags", 0x00);
   check_column("pair._0", 0x13);
   check_column("pair._1", 0x18);
   unsigned packed_pages = 0;
   for (const auto &cluster : desc.GetClusterIterable()) {
      for (unsigned column = 0; column < desc.GetNPhysicalColumns(); ++column) {
         const auto bits = desc.GetColumnDescriptor(column).GetBitsOnStorage();
         for (const auto &page : cluster.GetPageRange(column).GetPageInfos()) {
            require(page.HasChecksum());
            const auto stored = page.GetLocator().GetNBytesOnStorage();
            if (stored < (page.GetNElements() * bits + 7) / 8 && bits >= 16)
               ++packed_pages;
            std::cout << "page " << cluster.GetId() << ' ' << column << ' ' << page.GetNElements() << ' '
                      << page.GetLocator().GetPosition<std::uint64_t>() << ' ' << stored << '\n';
         }
      }
   }
   require((packed_pages > 0) == compressed);
   std::cout << "compressed " << packed_pages << '\n';
}

int main(int argc, char **argv)
{
   require(argc == 4);
   const bool compressed = std::string(argv[3]) == "zlib";
   if (std::string(argv[1]) == "generate")
      generate(argv[2], compressed);
   else
      inspect(argv[2], compressed);
}
