//! Typed access to the compiled geometry tables.

use super::{COMPILED, refuse_as};
use crate::R;
use hdf5_reader::{ByteOrder::LittleEndian, Datatype, Hdf5File, StringSize};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    F32,
    I32,
    U8,
    Text,
}

struct Column {
    name: String,
    at: usize,
    width: usize,
    kind: Kind,
}

/// A compound dataset held in memory.
pub(super) struct Table {
    path: String,
    columns: Vec<Column>,
    size: usize,
    raw: Vec<u8>,
}

impl Table {
    pub(super) fn read(file: &Hdf5File, path: &str) -> R<Self> {
        let data = match file.dataset(path) {
            Ok(data) => data,
            Err(_) => return refuse_as(COMPILED, format!("missing geometry table {path}")),
        };
        let Datatype::Compound { fields, .. } = data.dtype() else {
            return refuse_as(COMPILED, format!("{path} is not a table"));
        };
        let size = data.raw_element_size()?;
        let mut columns = Vec::new();
        for field in fields {
            let (kind, width) = match &field.datatype {
                Datatype::FloatingPoint {
                    size: 4,
                    byte_order: LittleEndian,
                } => (Kind::F32, 4),
                Datatype::FixedPoint {
                    size: 4,
                    byte_order: LittleEndian,
                    ..
                } => (Kind::I32, 4),
                Datatype::FixedPoint { size: 1, .. } => (Kind::U8, 1),
                Datatype::String {
                    size: StringSize::Fixed(size),
                    ..
                } => (Kind::Text, *size as usize),
                _ => {
                    return refuse_as(
                        COMPILED,
                        format!("{path} column {} has an unknown type", field.name),
                    );
                }
            };
            let at = field.byte_offset as usize;
            if at + width > size {
                return refuse_as(COMPILED, format!("{path} has an invalid layout"));
            }
            columns.push(Column {
                name: field.name.clone(),
                at,
                width,
                kind,
            });
        }
        let raw = data.read_raw_bytes()?;
        if size == 0 || !raw.len().is_multiple_of(size) {
            return refuse_as(COMPILED, format!("{path} has an invalid size"));
        }
        Ok(Self {
            path: path.to_owned(),
            columns,
            size,
            raw,
        })
    }

    pub(super) fn len(&self) -> usize {
        self.raw.len() / self.size
    }

    pub(super) fn has(&self, column: &str) -> bool {
        self.columns.iter().any(|c| c.name == column)
    }

    fn cell(&self, row: usize, column: &str, kind: Kind) -> R<&[u8]> {
        let found = self
            .columns
            .iter()
            .find(|c| c.name == column && c.kind == kind)
            .and_then(|c| {
                self.raw
                    .get(row * self.size + c.at..row * self.size + c.at + c.width)
            });
        match found {
            Some(bytes) => Ok(bytes),
            None => refuse_as(
                COMPILED,
                format!("{} has no usable {column} in row {row}", self.path),
            ),
        }
    }

    pub(super) fn f32(&self, row: usize, column: &str) -> R<f32> {
        Ok(f32::from_le_bytes(
            self.cell(row, column, Kind::F32)?.try_into()?,
        ))
    }

    /// NaN, the compiled form of a blank, when this geometry has no such column.
    pub(super) fn f32_or_blank(&self, row: usize, column: &str) -> R<f32> {
        if self.has(column) {
            self.f32(row, column)
        } else {
            Ok(f32::NAN)
        }
    }

    pub(super) fn i32(&self, row: usize, column: &str) -> R<i32> {
        Ok(i32::from_le_bytes(
            self.cell(row, column, Kind::I32)?.try_into()?,
        ))
    }

    pub(super) fn count(&self, row: usize, column: &str) -> R<usize> {
        match usize::try_from(self.i32(row, column)?) {
            Ok(count) => Ok(count),
            Err(_) => refuse_as(
                COMPILED,
                format!("{} {column} is negative in row {row}", self.path),
            ),
        }
    }

    pub(super) fn flag(&self, row: usize, column: &str) -> R<bool> {
        match self.cell(row, column, Kind::U8)? {
            [0] => Ok(false),
            [1] => Ok(true),
            _ => refuse_as(
                COMPILED,
                format!("{} {column} is not a flag in row {row}", self.path),
            ),
        }
    }

    pub(super) fn text(&self, row: usize, column: &str) -> R<&str> {
        let bytes = self.cell(row, column, Kind::Text)?;
        match std::str::from_utf8(bytes) {
            Ok(text) => Ok(text.trim_matches([' ', '\0'])),
            Err(_) => refuse_as(
                COMPILED,
                format!("{} {column} is not text in row {row}", self.path),
            ),
        }
    }
}

/// Rows of a two-dimensional numeric dataset.
pub(super) fn rows<const N: usize, T>(file: &Hdf5File, path: &str) -> R<Vec<[T; N]>>
where
    T: hdf5_reader::H5Type + Copy,
{
    let Ok(data) = file.dataset(path) else {
        return refuse_as(COMPILED, format!("missing geometry table {path}"));
    };
    if !matches!(data.shape(), [_, width] if *width == N as u64) {
        return refuse_as(COMPILED, format!("{path} does not have {N} columns"));
    }
    let array = data.read_array::<T>()?;
    let flat: Vec<T> = array.iter().copied().collect();
    Ok(flat.as_chunks::<N>().0.to_vec())
}

/// The part of `values` that an `Info` row (start, count) selects.
pub(super) fn slice<'a, T>(what: &str, values: &'a [T], start: i32, count: i32) -> R<&'a [T]> {
    usize::try_from(start)
        .ok()
        .zip(usize::try_from(count).ok())
        .and_then(|(start, count)| values.get(start..start.checked_add(count)?))
        .map_or_else(
            || refuse_as(COMPILED, format!("{what} index is out of range")),
            Ok,
        )
}
