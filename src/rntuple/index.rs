use super::{INDEX32_COLUMN, INDEX64_COLUMN, native::split_word, pages::Page};
use crate::Error;
use std::ops::Range;

#[derive(Clone, Copy)]
pub(super) struct IndexEncoding {
    width: usize,
    split: bool,
}

impl IndexEncoding {
    pub(super) fn from_code(code: u16) -> Option<Self> {
        let (width, split) = match code {
            INDEX32_COLUMN => (4, false),
            INDEX64_COLUMN => (8, false),
            0x1a => (4, true),
            0x1b => (8, true),
            _ => return None,
        };
        Some(Self { width, split })
    }

    /// `bytes` is the decoded storage, or empty for a synthetic zero page.
    pub(super) fn page(self, page: Page, bytes: &[u8]) -> IndexPage<'_> {
        debug_assert_eq!(
            bytes.len() as u64,
            if page.is_zero() {
                0
            } else {
                (page.end - page.first) * self.width as u64
            }
        );
        IndexPage {
            encoding: self,
            page,
            bytes,
        }
    }
}

pub(super) struct IndexPage<'a> {
    encoding: IndexEncoding,
    page: Page,
    bytes: &'a [u8],
}

impl IndexPage<'_> {
    pub(super) fn terminal(&self) -> Result<u64, Error> {
        let mut terminal = 0;
        self.visit(self.page.end - 1..self.page.end, |value| {
            terminal = value;
            Ok(())
        })?;
        Ok(terminal)
    }

    /// Visit the index values in an interval of this page's element coordinates.
    pub(super) fn visit(
        &self,
        elements: Range<u64>,
        mut accept: impl FnMut(u64) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if self.page.is_zero() {
            for _ in elements {
                accept(0)?;
            }
            return Ok(());
        }
        let start = (elements.start - self.page.first) as usize;
        let end = (elements.end - self.page.first) as usize;
        let width = self.encoding.width;
        if self.encoding.split {
            let stride = self.bytes.len() / width;
            let mut offset = 0u64;
            let max = if width == 4 {
                u64::from(u32::MAX)
            } else {
                u64::MAX
            };
            // Element zero is absolute. Rebuild the prefix before emitting any
            // requested elements, starting at the physical page boundary.
            for i in 0..end {
                offset = offset
                    .checked_add(split_word(self.bytes, stride, i))
                    .filter(|&value| value <= max)
                    .ok_or_else(|| {
                        self.page
                            .malformed("RNTuple index delta overflows its physical width")
                    })?;
                if i >= start {
                    accept(offset)?;
                }
            }
        } else {
            for word in self.bytes[start * width..end * width].chunks_exact(width) {
                let offset = if width == 4 {
                    u64::from(u32::from_le_bytes(word.try_into().unwrap()))
                } else {
                    u64::from_le_bytes(word.try_into().unwrap())
                };
                accept(offset)?;
            }
        }
        Ok(())
    }
}
