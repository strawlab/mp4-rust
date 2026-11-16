//! All ISO-MP4 boxes (atoms) and operations.
//!
//! * [ISO/IEC 14496-12](https://en.wikipedia.org/wiki/MPEG-4_Part_14) - ISO Base Media File Format (`QuickTime`, MPEG-4, etc)
//! * [ISO/IEC 14496-14](https://en.wikipedia.org/wiki/MPEG-4_Part_14) - MP4 file format
//! * ISO/IEC 14496-17 - Streaming text format
//! * [ISO 23009-1](https://www.iso.org/standard/79329.html) -Dynamic adaptive streaming over HTTP (DASH)
//!
//! <http://developer.apple.com/documentation/QuickTime/QTFF/index.html>
//! <http://www.adobe.com/devnet/video/articles/mp4_movie_atom.html>
//! <http://mp4ra.org/#/atoms>
//!
//! Supported Atoms:
//! ftyp
//! moov
//!     mvhd
//!     udta
//!         meta
//!             ilst
//!                 data
//!     trak
//!         tkhd
//!         mdia
//!             mdhd
//!             hdlr
//!             minf
//!                 stbl
//!                     stsd
//!                         avc1
//!                         hev1
//!                         mp4a
//!                         tx3g
//!                     stts
//!                     stsc
//!                     stsz
//!                     stss
//!                     stco
//!                     co64
//!                     ctts
//!                 dinf
//!                     dref
//!                 smhd
//!                 vmhd
//!         edts
//!             elst
//!     mvex
//!         mehd
//!         trex
//! emsg
//! moof
//!     mfhd
//!     traf
//!         tfhd
//!         tfdt
//!         trun
//! mdat
//! free
//!

use byteorder::{BigEndian, ReadBytesExt, WriteBytesExt};
use std::io::{Read, Seek, SeekFrom, Write};

use crate::{
    AacConfig, AvcConfig, DataType, Error, FixedPointI8, FixedPointU8, FixedPointU16, FourCC,
    HevcConfig, Metadata, MetadataKey, Result, Vp9Config,
};

pub(crate) mod avc1;
pub(crate) mod co64;
pub(crate) mod cslg;
pub(crate) mod ctts;
pub(crate) mod data;
pub(crate) mod dinf;
pub(crate) mod edts;
pub(crate) mod elst;
pub(crate) mod emsg;
pub(crate) mod ftyp;
pub(crate) mod hdlr;
pub(crate) mod hev1;
pub(crate) mod ilst;
pub(crate) mod mdhd;
pub(crate) mod mdia;
pub(crate) mod mehd;
pub(crate) mod meta;
pub(crate) mod mfhd;
pub(crate) mod minf;
pub(crate) mod moof;
pub(crate) mod moov;
pub(crate) mod mp4a;
pub(crate) mod mvex;
pub(crate) mod mvhd;
pub(crate) mod smhd;
pub(crate) mod stbl;
pub(crate) mod stco;
pub(crate) mod stsc;
pub(crate) mod stsd;
pub(crate) mod stss;
pub(crate) mod stsz;
pub(crate) mod stts;
pub(crate) mod tfdt;
pub(crate) mod tfhd;
pub(crate) mod tkhd;
pub(crate) mod traf;
pub(crate) mod trak;
pub(crate) mod trex;
pub(crate) mod trun;
pub(crate) mod tx3g;
pub(crate) mod udta;
pub(crate) mod vmhd;
pub(crate) mod vp09;
pub(crate) mod vpcc;

use crate::num::narrow;

pub use avc1::{Avc1Box, AvcCBox, AvcCHighProfileExt, NalUnit};
pub use co64::Co64Box;
pub use cslg::CslgBox;
pub use ctts::CttsBox;
pub use data::DataBox;
pub use dinf::DinfBox;
pub use edts::EdtsBox;
pub use elst::ElstBox;
pub use emsg::EmsgBox;
pub use ftyp::FtypBox;
pub use hdlr::HdlrBox;
pub use hev1::Hev1Box;
pub use ilst::IlstBox;
pub use mdhd::MdhdBox;
pub use mdia::MdiaBox;
pub use mehd::MehdBox;
pub use meta::MetaBox;
pub use mfhd::MfhdBox;
pub use minf::MinfBox;
pub use moof::MoofBox;
pub use moov::MoovBox;
pub use mp4a::Mp4aBox;
pub use mvex::MvexBox;
pub use mvhd::MvhdBox;
pub use smhd::SmhdBox;
pub use stbl::StblBox;
pub use stco::StcoBox;
pub use stsc::StscBox;
pub use stsd::StsdBox;
pub use stss::StssBox;
pub use stsz::StszBox;
pub use stts::SttsBox;
pub use tfdt::TfdtBox;
pub use tfhd::TfhdBox;
pub use tkhd::TkhdBox;
pub use traf::TrafBox;
pub use trak::TrakBox;
pub use trex::TrexBox;
pub use trun::TrunBox;
pub use tx3g::Tx3gBox;
pub use udta::UdtaBox;
pub use vmhd::VmhdBox;
pub use vp09::Vp09Box;
pub use vpcc::VpccBox;

pub const HEADER_SIZE: u64 = 8;
// const HEADER_LARGE_SIZE: u64 = 16;
pub const HEADER_EXT_SIZE: u64 = 4;

macro_rules! boxtype {
    ($( $name:ident => $fourcc:expr ),*) => {
        #[derive(Clone, Copy, PartialEq, Eq)]
        pub enum BoxType {
            $( $name, )*
            UnknownBox(u32),
        }

        /// The box types as `u32`, for matching.
        mod fourcc {
            $(
                #[expect(non_upper_case_globals, reason = "named as the BoxType variant")]
                pub(super) const $name: u32 = u32::from_be_bytes(*$fourcc);
            )*
        }

        impl From<u32> for BoxType {
            fn from(t: u32) -> BoxType {
                match t {
                    $( fourcc::$name => BoxType::$name, )*
                    _ => BoxType::UnknownBox(t),
                }
            }
        }

        impl From<BoxType> for u32 {
            fn from(b: BoxType) -> u32 {
                match b {
                    $( BoxType::$name => fourcc::$name, )*
                    BoxType::UnknownBox(t) => t,
                }
            }
        }
    }
}

boxtype! {
    FtypBox => b"ftyp",
    MvhdBox => b"mvhd",
    MfhdBox => b"mfhd",
    FreeBox => b"free",
    MdatBox => b"mdat",
    MoovBox => b"moov",
    MvexBox => b"mvex",
    MehdBox => b"mehd",
    TrexBox => b"trex",
    EmsgBox => b"emsg",
    MoofBox => b"moof",
    TkhdBox => b"tkhd",
    TfhdBox => b"tfhd",
    TfdtBox => b"tfdt",
    EdtsBox => b"edts",
    MdiaBox => b"mdia",
    ElstBox => b"elst",
    MdhdBox => b"mdhd",
    HdlrBox => b"hdlr",
    MinfBox => b"minf",
    VmhdBox => b"vmhd",
    StblBox => b"stbl",
    StsdBox => b"stsd",
    SttsBox => b"stts",
    CttsBox => b"ctts",
    CslgBox => b"cslg",
    StssBox => b"stss",
    StscBox => b"stsc",
    StszBox => b"stsz",
    StcoBox => b"stco",
    Co64Box => b"co64",
    TrakBox => b"trak",
    TrafBox => b"traf",
    TrunBox => b"trun",
    UdtaBox => b"udta",
    MetaBox => b"meta",
    DinfBox => b"dinf",
    DrefBox => b"dref",
    UrlBox  => b"url ",
    SmhdBox => b"smhd",
    Avc1Box => b"avc1",
    AvcCBox => b"avcC",
    Hev1Box => b"hev1",
    HvcCBox => b"hvcC",
    Mp4aBox => b"mp4a",
    EsdsBox => b"esds",
    Tx3gBox => b"tx3g",
    VpccBox => b"vpcC",
    Vp09Box => b"vp09",
    DataBox => b"data",
    IlstBox => b"ilst",
    NameBox => b"\xa9nam",
    DayBox => b"\xa9day",
    CovrBox => b"covr",
    DescBox => b"desc",
    WideBox => b"wide",
    WaveBox => b"wave"
}

pub trait Mp4Box: Sized {
    fn box_type(&self) -> BoxType;
    fn box_size(&self) -> u64;
    fn to_json(&self) -> Result<String>;
    fn summary(&self) -> Result<String>;
}

pub trait ReadBox<T>: Sized {
    fn read_box(_: T, size: u64) -> Result<Self>;
}

pub trait WriteBox<T>: Sized {
    fn write_box(&self, _: T) -> Result<u64>;
}

#[derive(Debug, Clone, Copy)]
pub struct BoxHeader {
    pub name: BoxType,
    pub size: u64,
}

impl BoxHeader {
    #[must_use]
    pub fn new(name: BoxType, size: u64) -> Self {
        Self { name, size }
    }

    // TODO: if size is 0, then this box is the last one in the file
    pub fn read<R: Read>(reader: &mut R) -> Result<Self> {
        // Create and read to buf.
        let mut buf = [0u8; 8]; // 8 bytes for box header.
        reader.read_exact(&mut buf)?;
        let [s0, s1, s2, s3, t0, t1, t2, t3] = buf;
        let size = u32::from_be_bytes([s0, s1, s2, s3]);
        let typ = u32::from_be_bytes([t0, t1, t2, t3]);

        // Get largesize if size is 1
        if size == 1 {
            reader.read_exact(&mut buf)?;
            let largesize = u64::from_be_bytes(buf);

            Ok(BoxHeader {
                name: BoxType::from(typ),

                // Subtract the length of the serialized largesize, as callers assume `size - HEADER_SIZE` is the length
                // of the box data. Disallow `largesize < 16`, or else a largesize of 8 will result in a BoxHeader::size
                // of 0, incorrectly indicating that the box data extends to the end of the stream.
                size: match largesize {
                    0 => 0,
                    1..=15 => return Err(Error::InvalidData("64-bit box size too small")),
                    16..=u64::MAX => largesize - 8,
                },
            })
        } else {
            Ok(BoxHeader {
                name: BoxType::from(typ),
                size: u64::from(size),
            })
        }
    }

    /// Read the header of a box which must lie within a parent box ending at
    /// file position `parent_end` (for a box at the top level, the end of the
    /// file).
    ///
    /// Besides what [`BoxHeader::read`] checks, this rejects a box smaller
    /// than its header, which would make a reader seek backwards (and so loop
    /// forever), and a box extending beyond its parent.
    pub(crate) fn read_within<R: Read + Seek>(reader: &mut R, parent_end: u64) -> Result<Self> {
        let header = Self::read(reader)?;
        header.check_within(reader, parent_end)?;
        Ok(header)
    }

    /// The checks of [`BoxHeader::read_within`], for a header just read from
    /// `reader`.
    pub(crate) fn check_within<S: Seek>(&self, reader: &mut S, parent_end: u64) -> Result<()> {
        if self.size < HEADER_SIZE {
            return Err(Error::InvalidData("box size smaller than its header"));
        }
        let end = box_start(reader)?.checked_add(self.size);
        if end.is_none_or(|end| end > parent_end) {
            return Err(Error::InvalidData("box extends beyond its parent"));
        }
        Ok(())
    }

    pub fn write<W: Write>(&self, writer: &mut W) -> Result<u64> {
        if self.size > u64::from(u32::MAX) {
            writer.write_u32::<BigEndian>(1)?;
            writer.write_u32::<BigEndian>(self.name.into())?;
            writer.write_u64::<BigEndian>(self.size)?;
            Ok(16)
        } else {
            writer.write_u32::<BigEndian>(narrow(self.size, "box size")?)?;
            writer.write_u32::<BigEndian>(self.name.into())?;
            Ok(8)
        }
    }
}

pub fn read_box_header_ext<R: Read>(reader: &mut R) -> Result<(u8, u32)> {
    let version = reader.read_u8()?;
    let flags = reader.read_u24::<BigEndian>()?;
    Ok((version, flags))
}

pub fn write_box_header_ext<W: Write>(w: &mut W, v: u8, f: u32) -> Result<u64> {
    w.write_u8(v)?;
    w.write_u24::<BigEndian>(f)?;
    Ok(4)
}

pub fn box_start<R: Seek>(seeker: &mut R) -> Result<u64> {
    seeker
        .stream_position()?
        .checked_sub(HEADER_SIZE)
        .ok_or(Error::InvalidData("box starts before the stream"))
}

pub fn skip_bytes<S: Seek>(seeker: &mut S, size: u64) -> Result<()> {
    let offset = i64::try_from(size).map_err(|_| Error::InvalidData("skip too large"))?;
    seeker.seek(SeekFrom::Current(offset))?;
    Ok(())
}

pub fn skip_bytes_to<S: Seek>(seeker: &mut S, pos: u64) -> Result<()> {
    seeker.seek(SeekFrom::Start(pos))?;
    Ok(())
}

pub fn skip_box<S: Seek>(seeker: &mut S, size: u64) -> Result<()> {
    let start = box_start(seeker)?;
    skip_bytes_to(seeker, start + size)?;
    Ok(())
}

pub fn write_zeros<W: Write>(writer: &mut W, size: u64) -> Result<()> {
    for _ in 0..size {
        writer.write_u8(0)?;
    }
    Ok(())
}

mod value_u32 {
    use crate::types::FixedPointU16;
    use serde::{self, Serializer};

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde's serialize_with passes a reference"
    )]
    pub(super) fn serialize<S>(fixed: &FixedPointU16, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_u16(fixed.value())
    }
}

mod value_i16 {
    use crate::types::FixedPointI8;
    use serde::{self, Serializer};

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde's serialize_with passes a reference"
    )]
    pub(super) fn serialize<S>(fixed: &FixedPointI8, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_i8(fixed.value())
    }
}

mod value_u8 {
    use crate::types::FixedPointU8;
    use serde::{self, Serializer};

    #[expect(
        clippy::trivially_copy_pass_by_ref,
        reason = "serde's serialize_with passes a reference"
    )]
    pub(super) fn serialize<S>(fixed: &FixedPointU8, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_u8(fixed.value())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_box_type_fourcc() {
        assert_eq!(BoxType::from(0x6674_7970), BoxType::FtypBox);
        assert_eq!(u32::from(BoxType::UrlBox), 0x7572_6c20);
        assert_eq!(u32::from(BoxType::NameBox), 0xa96e_616d);
        assert_eq!(BoxType::from(0x1234_5678), BoxType::UnknownBox(0x1234_5678));
        assert_eq!(BoxType::FtypBox.to_string(), "ftyp");
    }

    #[test]
    fn test_fourcc() {
        let ftyp_fcc = 0x6674_7970;
        let ftyp_value = FourCC::from(ftyp_fcc);
        assert_eq!(&ftyp_value.value[..], b"ftyp");
        let ftyp_fcc2: u32 = ftyp_value.into();
        assert_eq!(ftyp_fcc, ftyp_fcc2);
    }

    #[test]
    fn test_largesize_too_small() {
        let error = BoxHeader::read(&mut &[0, 0, 0, 1, 1, 2, 3, 4, 0, 0, 0, 0, 0, 0, 0, 7][..]);
        assert!(matches!(error, Err(Error::InvalidData(_))));
    }

    #[test]
    fn test_zero_largesize() {
        let error = BoxHeader::read(&mut &[0, 0, 0, 1, 1, 2, 3, 4, 0, 0, 0, 0, 0, 0, 0, 8][..]);
        assert!(matches!(error, Err(Error::InvalidData(_))));
    }

    #[test]
    fn test_nonzero_largesize_too_small() {
        let error = BoxHeader::read(&mut &[0, 0, 0, 1, 1, 2, 3, 4, 0, 0, 0, 0, 0, 0, 0, 15][..]);
        assert!(matches!(error, Err(Error::InvalidData(_))));
    }

    #[test]
    fn test_valid_largesize() {
        let header = BoxHeader::read(&mut &[0, 0, 0, 1, 1, 2, 3, 4, 0, 0, 0, 0, 0, 0, 0, 16][..]);
        assert!(matches!(header, Ok(BoxHeader { size: 8, .. })));
    }
}
