//! ROOT 3–5 counted histogram frames. These dictionaries identify each
//! base by version alone. Their checksums predate recursive base hashes,
//! so resolve the entire chain before interpreting the concrete class.
use super::*;
use crate::SourceClass;
use crate::objects::plots::same_field;

// The concrete version and checksum are identical across all four
// historical producers, including the change to TH3's statistics.
pub(super) fn storage(name: &[u8]) -> Option<(u16, u32, [u32; 2])> {
    let [b'T', b'H', dimension @ b'1'..=b'3', suffix] = *name else {
        return None;
    };
    let (hashes, array) = match suffix {
        b'C' => (
            [0x0b27a2bf, 0x0b2a5f45, 0x0b2d1bcb],
            [0xf2817d59, 0x868d69a1],
        ),
        b'S' => (
            [0x0b360d5f, 0x0b38c9e5, 0x0b3b866b],
            [0xd4c6c997, 0x7afd17cf],
        ),
        b'I' => (
            [0x0b2d0abb, 0x0b2fc741, 0x0b3283c7],
            [0xdb6344fe, 0xb67d6e6e],
        ),
        b'F' => (
            [0x0b2a56bd, 0x0b2d1343, 0x0b2fcfc9],
            [0x4700fa2e, 0x7f08cd1e],
        ),
        b'D' => (
            [0x0b288969, 0x0b2b45ef, 0x0b2e0275],
            [0xf60a3ff1, 0xa65c40f9],
        ),
        _ => return None,
    };
    let i = usize::from(dimension - b'1');
    Some(([1, 3, 3][i], hashes[i], array))
}

fn fields<'a>(
    source: &SourceClass,
    expected: impl IntoIterator<Item = &'a Element>,
    bases: &[u16],
) -> Option<()> {
    let mut members = source.members();
    // Before ROOT 4, Bool_t was an unsigned byte (kUChar).
    let time_display = Element::member(
        b"TStreamerBasicType",
        b"fTimeDisplay",
        b"",
        b"Bool_t",
        11,
        1,
    );
    for (i, field) in expected.into_iter().enumerate() {
        let member = members.next()?;
        let field = if source.version() == 7 && field.name == b"fTimeDisplay" {
            &time_display
        } else {
            field
        };
        if !same_field(&member, field, source.version())
            || member.base_version != bases.get(i).copied()
            || member.base_checksum.is_some()
        {
            return None;
        }
    }
    members.next().is_none().then_some(())
}

pub(super) fn qualify(catalog: &SourceCatalog, class: &Class) -> Option<Layouts> {
    let (version, checksum, arrays) = storage(class.name)?;
    let get = |name: &[u8], version, hash| {
        let source = catalog.resolve(name, Some(version)).ok()?;
        (source.checksum() == Some(hash)).then_some(source)
    };
    let concrete = get(class.name, version, checksum)?;
    let parent = concrete.members().next()?.base_version?;
    fields(&concrete, class.elements, &[parent, 1])?;
    let storage = catalog.resolve(class.elements[1].name, Some(1)).ok()?;
    if !arrays.contains(&storage.checksum()?) {
        return None;
    }

    // The layout of each dimension is selected from its own dictionary.
    let (th1, wrapper) = match class.elements[0].name {
        b"TH1" => (parent, None),
        b"TH2" => {
            let hash = match parent {
                3 => 0xbf2601d9,
                4 => 0xecab76e7,
                _ => return None,
            };
            let source = get(b"TH2", parent, hash)?;
            let th1 = source.members().next()?.base_version?;
            fields(&source, TH2.elements, &[th1])?;
            (th1, Some(parent))
        }
        b"TH3" => {
            let hash = match parent {
                3 => 0x013f100c,
                4 => 0x5f788455,
                5 => 0x67cc93e2,
                _ => return None,
            };
            let source = get(b"TH3", parent, hash)?;
            let th1 = source.members().next()?.base_version?;
            let members = if parent == 3 {
                &TH3.elements[..2]
            } else {
                TH3.elements
            };
            fields(&source, members, &[th1, 1])?;
            get(b"TAtt3D", 1, 0x757a)?;
            (th1, Some(parent))
        }
        _ => return None,
    };
    let hash = match th1 {
        4 => 0xcf9da94d,
        5 => 0x079e5b52,
        6 => 0xe9426be5,
        _ => return None,
    };
    let base = get(b"TH1", th1, hash)?;
    let marker = base.members().nth(3)?.base_version?;
    if !matches!(marker, 1 | 2) {
        return None;
    }
    fields(
        &base,
        TH1.elements
            .iter()
            .take_while(|e| e.name != b"fBinStatErrOpt"),
        &[1, 1, 1, marker],
    )?;
    get(b"TArray", 1, 0x03f126b3)?;
    get(b"TObject", 1, 0x52d96731)?;
    get(b"TNamed", 1, 0xfbe93f79)?;
    get(b"TAttLine", 1, 0x51a23e92)?;
    get(b"TAttFill", 1, 0x47c56358)?;
    get(b"TAttMarker", marker, 0xfacd2184)?;
    get(b"TAttAxis", 4, 0x532a3b8c)?;

    let mut layouts = Layouts::default();
    layouts.histograms[usize::from(version)] = Some(Base {
        th1,
        wrapper,
        style: 1,
        marker,
    });
    for (v, hash) in [(7, 0x1acea79b), (8, 0xbee2b191), (9, 0x7e21be41)] {
        if let Some(source) = get(b"TAxis", v, hash) {
            let expected = T_AXIS
                .elements
                .iter()
                .filter(|e| e.name != b"fModLabs" && (v >= 8 || e.name != b"fBits2"));
            layouts.axes[usize::from(v)] = fields(&source, expected, &[1, 4]).is_some();
        }
    }
    layouts.axes.contains(&true).then_some(layouts)
}
