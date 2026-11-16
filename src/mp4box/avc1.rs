use byteorder::{BigEndian, ReadBytesExt, WriteBytesExt};
use serde::Serialize;
use std::io::{Read, Seek, Write};

use crate::mp4box::{
    AvcConfig, BoxHeader, BoxType, Error, FixedPointU16, HEADER_SIZE, Mp4Box, ReadBox, Result,
    WriteBox, box_start, skip_bytes, skip_bytes_to, value_u32, write_zeros,
};
use crate::num::{narrow, to_usize, usize_to_u64};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Avc1Box {
    pub data_reference_index: u16,
    pub width: u16,
    pub height: u16,

    #[serde(with = "value_u32")]
    pub horizresolution: FixedPointU16,

    #[serde(with = "value_u32")]
    pub vertresolution: FixedPointU16,
    pub frame_count: u16,
    pub depth: u16,
    pub avcc: AvcCBox,
}

impl Default for Avc1Box {
    fn default() -> Self {
        Avc1Box {
            data_reference_index: 0,
            width: 0,
            height: 0,
            horizresolution: FixedPointU16::new(0x48),
            vertresolution: FixedPointU16::new(0x48),
            frame_count: 1,
            depth: 0x0018,
            avcc: AvcCBox::default(),
        }
    }
}

impl Avc1Box {
    #[must_use]
    pub fn new(config: &AvcConfig) -> Self {
        Avc1Box {
            data_reference_index: 1,
            width: config.width,
            height: config.height,
            horizresolution: FixedPointU16::new(0x48),
            vertresolution: FixedPointU16::new(0x48),
            frame_count: 1,
            depth: 0x0018,
            avcc: AvcCBox::new(&config.seq_param_set, &config.pic_param_set),
        }
    }

    #[must_use]
    pub fn get_type(&self) -> BoxType {
        BoxType::Avc1Box
    }

    #[must_use]
    pub fn get_size(&self) -> u64 {
        HEADER_SIZE + 8 + 70 + self.avcc.box_size()
    }
}

impl Mp4Box for Avc1Box {
    fn box_type(&self) -> BoxType {
        self.get_type()
    }

    fn box_size(&self) -> u64 {
        self.get_size()
    }

    fn to_json(&self) -> Result<String> {
        Ok(serde_json::to_string(self)?)
    }

    fn summary(&self) -> Result<String> {
        let s = format!(
            "data_reference_index={} width={} height={} frame_count={}",
            self.data_reference_index, self.width, self.height, self.frame_count
        );
        Ok(s)
    }
}

impl<R: Read + Seek> ReadBox<&mut R> for Avc1Box {
    fn read_box(reader: &mut R, size: u64) -> Result<Self> {
        let start = box_start(reader)?;

        reader.read_u32::<BigEndian>()?; // reserved
        reader.read_u16::<BigEndian>()?; // reserved
        let data_reference_index = reader.read_u16::<BigEndian>()?;

        reader.read_u32::<BigEndian>()?; // pre-defined, reserved
        reader.read_u64::<BigEndian>()?; // pre-defined
        reader.read_u32::<BigEndian>()?; // pre-defined
        let width = reader.read_u16::<BigEndian>()?;
        let height = reader.read_u16::<BigEndian>()?;
        let horizresolution = FixedPointU16::new_raw(reader.read_u32::<BigEndian>()?);
        let vertresolution = FixedPointU16::new_raw(reader.read_u32::<BigEndian>()?);
        reader.read_u32::<BigEndian>()?; // reserved
        let frame_count = reader.read_u16::<BigEndian>()?;
        skip_bytes(reader, 32)?; // compressorname
        let depth = reader.read_u16::<BigEndian>()?;
        reader.read_i16::<BigEndian>()?; // pre-defined

        let end = start + size;
        loop {
            let current = reader.stream_position()?;
            if current >= end {
                return Err(Error::InvalidData("avcc not found"));
            }
            let header = BoxHeader::read_within(reader, end)?;
            let BoxHeader { name, size: s } = header;
            if name == BoxType::AvcCBox {
                let avcc = AvcCBox::read_box(reader, s)?;

                skip_bytes_to(reader, start + size)?;

                return Ok(Avc1Box {
                    data_reference_index,
                    width,
                    height,
                    horizresolution,
                    vertresolution,
                    frame_count,
                    depth,
                    avcc,
                });
            }
            skip_bytes_to(reader, current + s)?;
        }
    }
}

impl<W: Write> WriteBox<&mut W> for Avc1Box {
    fn write_box(&self, writer: &mut W) -> Result<u64> {
        let size = self.box_size();
        BoxHeader::new(self.box_type(), size).write(writer)?;

        writer.write_u32::<BigEndian>(0)?; // reserved
        writer.write_u16::<BigEndian>(0)?; // reserved
        writer.write_u16::<BigEndian>(self.data_reference_index)?;

        writer.write_u32::<BigEndian>(0)?; // pre-defined, reserved
        writer.write_u64::<BigEndian>(0)?; // pre-defined
        writer.write_u32::<BigEndian>(0)?; // pre-defined
        writer.write_u16::<BigEndian>(self.width)?;
        writer.write_u16::<BigEndian>(self.height)?;
        writer.write_u32::<BigEndian>(self.horizresolution.raw_value())?;
        writer.write_u32::<BigEndian>(self.vertresolution.raw_value())?;
        writer.write_u32::<BigEndian>(0)?; // reserved
        writer.write_u16::<BigEndian>(self.frame_count)?;
        // skip compressorname
        write_zeros(writer, 32)?;
        writer.write_u16::<BigEndian>(self.depth)?;
        writer.write_i16::<BigEndian>(-1)?; // pre-defined

        self.avcc.write_box(writer)?;

        Ok(size)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct AvcCBox {
    pub configuration_version: u8,
    pub avc_profile_indication: u8,
    pub profile_compatibility: u8,
    pub avc_level_indication: u8,
    /// The size in bytes of the NAL unit length fields in the samples, minus
    /// one: 0, 1 or 3. Only the low two bits are written.
    pub length_size_minus_one: u8,
    pub sequence_parameter_sets: Vec<NalUnit>,
    pub picture_parameter_sets: Vec<NalUnit>,
    /// The fields which follow the picture parameter sets for profiles other
    /// than Baseline, Main and Extended. `None` if absent.
    pub high_profile_ext: Option<AvcCHighProfileExt>,
}

/// The part of an `avcC` box (ISO/IEC 14496-15, 5.3.3.1) which is present
/// for profiles other than Baseline (66), Main (77) and Extended (88), such
/// as High (100) and High 4:4:4 Predictive (244).
///
/// The first edition of 14496-15 required these fields only for profiles
/// 100, 110, 122 and 144; later editions, and ffmpeg, write them for every
/// profile but 66, 77 and 88. Older writers (including this crate before it
/// wrote them) omit them, so a box read from a file may lack them.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct AvcCHighProfileExt {
    /// `chroma_format_idc` of the SPS: 0 monochrome, 1 4:2:0, 2 4:2:2, 3
    /// 4:4:4.
    pub chroma_format: u8,
    pub bit_depth_luma_minus8: u8,
    pub bit_depth_chroma_minus8: u8,
    pub sequence_parameter_set_exts: Vec<NalUnit>,
}

impl AvcCHighProfileExt {
    fn size(&self) -> u64 {
        let mut size = 4;
        for sps_ext in &self.sequence_parameter_set_exts {
            size += usize_to_u64(sps_ext.size());
        }
        size
    }
}

/// Whether an `avcC` box for `profile_idc` carries an [`AvcCHighProfileExt`].
fn has_high_profile_ext(profile_idc: u8) -> bool {
    !matches!(profile_idc, 66 | 77 | 88)
}

impl AvcCBox {
    /// An `avcC` box for one SPS and one PPS, each a NAL unit without start
    /// code.
    ///
    /// For profiles which need it, the [`AvcCHighProfileExt`] is filled from
    /// the SPS. If the SPS cannot be parsed, it is left out.
    #[must_use]
    pub fn new(sps: &[u8], pps: &[u8]) -> Self {
        let high_profile_ext = if has_high_profile_ext(sps[1]) {
            parse_sps_format(sps).map(|format| AvcCHighProfileExt {
                chroma_format: format.chroma_format_idc,
                bit_depth_luma_minus8: format.bit_depth_luma_minus8,
                bit_depth_chroma_minus8: format.bit_depth_chroma_minus8,
                sequence_parameter_set_exts: vec![],
            })
        } else {
            None
        };
        Self {
            configuration_version: 1,
            avc_profile_indication: sps[1],
            profile_compatibility: sps[2],
            avc_level_indication: sps[3],
            length_size_minus_one: 3, // NAL unit lengths are 4 bytes
            sequence_parameter_sets: vec![NalUnit::from(sps)],
            picture_parameter_sets: vec![NalUnit::from(pps)],
            high_profile_ext,
        }
    }
}

/// The sample format declared by an SPS.
#[derive(Debug, PartialEq, Eq)]
struct SpsFormat {
    chroma_format_idc: u8,
    bit_depth_luma_minus8: u8,
    bit_depth_chroma_minus8: u8,
}

/// Profiles whose SPS carries `chroma_format_idc` and the bit depths (H.264
/// 7.3.2.1.1). In all others they are implied: 4:2:0, 8 bit.
fn sps_has_format_fields(profile_idc: u8) -> bool {
    matches!(
        profile_idc,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    )
}

/// Read the sample format from `sps`, a NAL unit without start code. `None`
/// if it is not an SPS or is truncated.
fn parse_sps_format(sps: &[u8]) -> Option<SpsFormat> {
    if sps.len() < 4 || sps[0] & 0x1F != 7 {
        return None;
    }
    let profile_idc = sps[1];
    if !sps_has_format_fields(profile_idc) {
        return Some(SpsFormat {
            chroma_format_idc: 1,
            bit_depth_luma_minus8: 0,
            bit_depth_chroma_minus8: 0,
        });
    }
    let rbsp = remove_emulation_prevention(&sps[4..]);
    let mut bits = BitReader::new(&rbsp);
    let _seq_parameter_set_id = bits.read_ue()?;
    let chroma_format_idc = bits.read_ue()?;
    if chroma_format_idc == 3 {
        let _separate_colour_plane_flag = bits.read_bit()?;
    }
    let bit_depth_luma_minus8 = bits.read_ue()?;
    let bit_depth_chroma_minus8 = bits.read_ue()?;
    // The avcC fields are 2 and 3 bits wide.
    if chroma_format_idc > 3 || bit_depth_luma_minus8 > 7 || bit_depth_chroma_minus8 > 7 {
        return None;
    }
    Some(SpsFormat {
        chroma_format_idc: u8::try_from(chroma_format_idc).ok()?,
        bit_depth_luma_minus8: u8::try_from(bit_depth_luma_minus8).ok()?,
        bit_depth_chroma_minus8: u8::try_from(bit_depth_chroma_minus8).ok()?,
    })
}

/// Remove the `emulation_prevention_three_byte`s (H.264 7.4.1) from NAL unit
/// payload `ebsp`.
fn remove_emulation_prevention(ebsp: &[u8]) -> Vec<u8> {
    let mut rbsp = Vec::with_capacity(ebsp.len());
    let mut zeros = 0;
    for &byte in ebsp {
        if zeros >= 2 && byte == 3 {
            zeros = 0;
            continue;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        rbsp.push(byte);
    }
    rbsp
}

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn read_bit(&mut self) -> Option<bool> {
        let byte = *self.data.get(self.pos / 8)?;
        let bit = (byte >> (7 - self.pos % 8)) & 1;
        self.pos += 1;
        Some(bit == 1)
    }

    /// An unsigned Exp-Golomb code, `ue(v)` (H.264 9.1).
    fn read_ue(&mut self) -> Option<u32> {
        let mut leading_zeros = 0;
        while !self.read_bit()? {
            leading_zeros += 1;
            if leading_zeros > 31 {
                return None;
            }
        }
        let mut value: u64 = 1;
        for _ in 0..leading_zeros {
            value = (value << 1) | u64::from(self.read_bit()?);
        }
        TryFrom::try_from(value - 1).ok()
    }
}

impl Mp4Box for AvcCBox {
    fn box_type(&self) -> BoxType {
        BoxType::AvcCBox
    }

    fn box_size(&self) -> u64 {
        let mut size = HEADER_SIZE + 7;
        for sps in &self.sequence_parameter_sets {
            size += usize_to_u64(sps.size());
        }
        for pps in &self.picture_parameter_sets {
            size += usize_to_u64(pps.size());
        }
        if let Some(ext) = &self.high_profile_ext {
            size += ext.size();
        }
        size
    }

    fn to_json(&self) -> Result<String> {
        Ok(serde_json::to_string(self)?)
    }

    fn summary(&self) -> Result<String> {
        let s = format!("avc_profile_indication={}", self.avc_profile_indication);
        Ok(s)
    }
}

impl<R: Read + Seek> ReadBox<&mut R> for AvcCBox {
    fn read_box(reader: &mut R, size: u64) -> Result<Self> {
        let start = box_start(reader)?;

        let configuration_version = reader.read_u8()?;
        let avc_profile_indication = reader.read_u8()?;
        let profile_compatibility = reader.read_u8()?;
        let avc_level_indication = reader.read_u8()?;
        let length_size_minus_one = reader.read_u8()? & 0x3;
        let num_of_spss = reader.read_u8()? & 0x1F;
        let mut sequence_parameter_sets = Vec::with_capacity(to_usize(num_of_spss));
        for _ in 0..num_of_spss {
            let nal_unit = NalUnit::read(reader)?;
            sequence_parameter_sets.push(nal_unit);
        }
        let num_of_ppss = reader.read_u8()?;
        let mut picture_parameter_sets = Vec::with_capacity(to_usize(num_of_ppss));
        for _ in 0..num_of_ppss {
            let nal_unit = NalUnit::read(reader)?;
            picture_parameter_sets.push(nal_unit);
        }

        // Older writers omit the extension even where it is required, so read
        // it only if the box has room for it.
        let high_profile_ext = if has_high_profile_ext(avc_profile_indication)
            && reader.stream_position()? + 4 <= start + size
        {
            let chroma_format = reader.read_u8()? & 0x3;
            let bit_depth_luma_minus8 = reader.read_u8()? & 0x7;
            let bit_depth_chroma_minus8 = reader.read_u8()? & 0x7;
            let num_of_sps_exts = reader.read_u8()?;
            let mut sequence_parameter_set_exts = Vec::with_capacity(to_usize(num_of_sps_exts));
            for _ in 0..num_of_sps_exts {
                sequence_parameter_set_exts.push(NalUnit::read(reader)?);
            }
            Some(AvcCHighProfileExt {
                chroma_format,
                bit_depth_luma_minus8,
                bit_depth_chroma_minus8,
                sequence_parameter_set_exts,
            })
        } else {
            None
        };

        skip_bytes_to(reader, start + size)?;

        Ok(AvcCBox {
            configuration_version,
            avc_profile_indication,
            profile_compatibility,
            avc_level_indication,
            length_size_minus_one,
            sequence_parameter_sets,
            picture_parameter_sets,
            high_profile_ext,
        })
    }
}

impl<W: Write> WriteBox<&mut W> for AvcCBox {
    fn write_box(&self, writer: &mut W) -> Result<u64> {
        let size = self.box_size();
        BoxHeader::new(self.box_type(), size).write(writer)?;

        writer.write_u8(self.configuration_version)?;
        writer.write_u8(self.avc_profile_indication)?;
        writer.write_u8(self.profile_compatibility)?;
        writer.write_u8(self.avc_level_indication)?;
        writer.write_u8((self.length_size_minus_one & 0x3) | 0xFC)?;
        // numOfSequenceParameterSets is 5 bits wide.
        let num_of_spss: u8 = narrow(self.sequence_parameter_sets.len(), "too many SPS")?;
        if num_of_spss > 0x1F {
            return Err(Error::InvalidData("too many SPS"));
        }
        writer.write_u8(num_of_spss | 0xE0)?;
        for sps in &self.sequence_parameter_sets {
            sps.write(writer)?;
        }
        writer.write_u8(narrow(
            self.picture_parameter_sets.len(),
            "too many entries for a u8 count",
        )?)?;
        for pps in &self.picture_parameter_sets {
            pps.write(writer)?;
        }
        if let Some(ext) = &self.high_profile_ext {
            writer.write_u8(ext.chroma_format | 0xFC)?;
            writer.write_u8(ext.bit_depth_luma_minus8 | 0xF8)?;
            writer.write_u8(ext.bit_depth_chroma_minus8 | 0xF8)?;
            writer.write_u8(narrow(
                ext.sequence_parameter_set_exts.len(),
                "too many entries for a u8 count",
            )?)?;
            for sps_ext in &ext.sequence_parameter_set_exts {
                sps_ext.write(writer)?;
            }
        }
        Ok(size)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct NalUnit {
    pub bytes: Vec<u8>,
}

impl From<&[u8]> for NalUnit {
    fn from(bytes: &[u8]) -> Self {
        Self {
            bytes: bytes.to_vec(),
        }
    }
}

impl NalUnit {
    fn size(&self) -> usize {
        2 + self.bytes.len()
    }

    fn read<R: Read + Seek>(reader: &mut R) -> Result<Self> {
        let length = usize::from(reader.read_u16::<BigEndian>()?);
        let mut bytes = vec![0u8; length];
        reader.read_exact(&mut bytes)?;
        Ok(NalUnit { bytes })
    }

    fn write<W: Write>(&self, writer: &mut W) -> Result<u64> {
        writer.write_u16::<BigEndian>(narrow(self.bytes.len(), "too long for a u16 length")?)?;
        writer.write_all(&self.bytes)?;
        Ok(usize_to_u64(self.size()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mp4box::BoxHeader;
    use std::io::Cursor;

    #[test]
    fn test_avc1() {
        let src_box = Avc1Box {
            data_reference_index: 1,
            width: 320,
            height: 240,
            horizresolution: FixedPointU16::new(0x48),
            vertresolution: FixedPointU16::new(0x48),
            frame_count: 1,
            depth: 24,
            avcc: AvcCBox {
                configuration_version: 1,
                avc_profile_indication: 100,
                profile_compatibility: 0,
                avc_level_indication: 13,
                length_size_minus_one: 3,
                sequence_parameter_sets: vec![NalUnit {
                    bytes: vec![
                        0x67, 0x64, 0x00, 0x0D, 0xAC, 0xD9, 0x41, 0x41, 0xFA, 0x10, 0x00, 0x00,
                        0x03, 0x00, 0x10, 0x00, 0x00, 0x03, 0x03, 0x20, 0xF1, 0x42, 0x99, 0x60,
                    ],
                }],
                picture_parameter_sets: vec![NalUnit {
                    bytes: vec![0x68, 0xEB, 0xE3, 0xCB, 0x22, 0xC0],
                }],
                high_profile_ext: Some(AvcCHighProfileExt {
                    chroma_format: 1,
                    bit_depth_luma_minus8: 0,
                    bit_depth_chroma_minus8: 0,
                    sequence_parameter_set_exts: vec![],
                }),
            },
        };
        let mut buf = Vec::new();
        src_box.write_box(&mut buf).unwrap();
        assert_eq!(buf.len(), usize::try_from(src_box.box_size()).unwrap());

        let mut reader = Cursor::new(&buf);
        let header = BoxHeader::read(&mut reader).unwrap();
        assert_eq!(header.name, BoxType::Avc1Box);
        assert_eq!(src_box.box_size(), header.size);

        let dst_box = Avc1Box::read_box(&mut reader, header.size).unwrap();
        assert_eq!(src_box, dst_box);
    }

    /// High profile 4:2:0 8 bit, from the box above.
    const SPS_HIGH: [u8; 24] = [
        0x67, 0x64, 0x00, 0x0D, 0xAC, 0xD9, 0x41, 0x41, 0xFA, 0x10, 0x00, 0x00, 0x03, 0x00, 0x10,
        0x00, 0x00, 0x03, 0x03, 0x20, 0xF1, 0x42, 0x99, 0x60,
    ];
    /// High 4:4:4 Predictive: ue(0) id, ue(3) `chroma_format_idc`,
    /// `separate_colour_plane_flag` 0, ue(0), ue(0).
    const SPS_444: [u8; 6] = [0x67, 244, 0x00, 0x1F, 0b1001_0001, 0b1000_0000];
    /// High 10 Intra-style monochrome 12 bit: ue(0) id, ue(0)
    /// `chroma_format_idc`, ue(4), ue(4).
    const SPS_MONO12: [u8; 6] = [0x67, 110, 0x00, 0x1F, 0b1100_1010, 0b0101_0000];
    /// Baseline: no format fields, and no avcC extension.
    const SPS_BASELINE: [u8; 5] = [0x67, 66, 0xC0, 0x1E, 0b1000_0000];

    #[test]
    fn test_parse_sps_format() {
        let format = |chroma_format_idc, bit_depth_luma_minus8, bit_depth_chroma_minus8| {
            Some(SpsFormat {
                chroma_format_idc,
                bit_depth_luma_minus8,
                bit_depth_chroma_minus8,
            })
        };
        assert_eq!(parse_sps_format(&SPS_HIGH), format(1, 0, 0));
        assert_eq!(parse_sps_format(&SPS_444), format(3, 0, 0));
        assert_eq!(parse_sps_format(&SPS_MONO12), format(0, 4, 4));
        assert_eq!(parse_sps_format(&SPS_BASELINE), format(1, 0, 0));
        // Not an SPS, and truncated.
        assert_eq!(parse_sps_format(&[0x68, 100, 0, 0x1F, 0x80]), None);
        assert_eq!(parse_sps_format(&SPS_444[..4]), None);
    }

    #[test]
    fn test_remove_emulation_prevention() {
        assert_eq!(
            remove_emulation_prevention(&[0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x03, 0x00, 0x03]),
            [0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x03]
        );
    }

    #[test]
    fn test_avcc_new_extension() {
        let ext = |sps: &[u8]| AvcCBox::new(sps, &[0x68, 0xCE, 0x38, 0x80]).high_profile_ext;
        let expected = |chroma_format, bit_depth_luma_minus8, bit_depth_chroma_minus8| {
            Some(AvcCHighProfileExt {
                chroma_format,
                bit_depth_luma_minus8,
                bit_depth_chroma_minus8,
                sequence_parameter_set_exts: vec![],
            })
        };
        assert_eq!(ext(&SPS_HIGH), expected(1, 0, 0));
        assert_eq!(ext(&SPS_444), expected(3, 0, 0));
        assert_eq!(ext(&SPS_MONO12), expected(0, 4, 4));
        assert_eq!(ext(&SPS_BASELINE), None);
    }

    /// Write and read back `src_box`.
    fn roundtrip(src_box: &AvcCBox) -> (Vec<u8>, AvcCBox) {
        let mut buf = Vec::new();
        src_box.write_box(&mut buf).unwrap();
        assert_eq!(buf.len(), usize::try_from(src_box.box_size()).unwrap());
        let mut reader = Cursor::new(&buf);
        let header = BoxHeader::read(&mut reader).unwrap();
        assert_eq!(header.name, BoxType::AvcCBox);
        let dst_box = AvcCBox::read_box(&mut reader, header.size).unwrap();
        (buf, dst_box)
    }

    #[test]
    fn test_avcc_444_bytes() {
        let pps = [0x68, 0xCE, 0x38, 0x80];
        let src_box = AvcCBox::new(&SPS_444, &pps);
        let (buf, dst_box) = roundtrip(&src_box);
        assert_eq!(src_box, dst_box);
        // The extension follows the PPS: reserved bits set, chroma_format 3,
        // 8 bit luma and chroma, no SPS extensions.
        assert_eq!(buf[buf.len() - 4..], [0xFF, 0xF8, 0xF8, 0x00]);
    }

    #[test]
    fn test_avcc_new_length_size() {
        // 4 byte NAL unit lengths, as the samples are written. This survives
        // a round trip unchanged.
        let src_box = AvcCBox::new(&SPS_HIGH, &[0x68, 0xCE, 0x38, 0x80]);
        assert_eq!(src_box.length_size_minus_one, 3);
        let (buf, dst_box) = roundtrip(&src_box);
        assert_eq!(buf[usize::try_from(HEADER_SIZE).unwrap() + 4], 0xFF);
        assert_eq!(dst_box.length_size_minus_one, 3);
    }

    #[test]
    fn test_avcc_without_extension() {
        // As written for a High profile stream by older writers: the box ends
        // after the PPS. It is read, without extension.
        let mut src_box = AvcCBox::new(&SPS_HIGH, &[0x68, 0xCE, 0x38, 0x80]);
        src_box.high_profile_ext = None;
        let (_, dst_box) = roundtrip(&src_box);
        assert_eq!(src_box, dst_box);

        let src_box = AvcCBox::new(&SPS_BASELINE, &[0x68, 0xCE, 0x38, 0x80]);
        let (_, dst_box) = roundtrip(&src_box);
        assert_eq!(src_box, dst_box);
    }
}
