use bytes::BytesMut;
use std::cmp;
use std::convert::TryFrom;
use std::io::{Read, Seek, SeekFrom, Write};
use std::time::Duration;

use crate::mp4box::edts::EdtsBox;
use crate::mp4box::elst::{ElstBox, ElstEntry};
use crate::mp4box::traf::TrafBox;
use crate::mp4box::trak::TrakBox;
use crate::mp4box::trun::TrunBox;
use crate::mp4box::{
    avc1::Avc1Box, co64::Co64Box, ctts::CttsBox, ctts::CttsEntry, hev1::Hev1Box, mp4a::Mp4aBox,
    smhd::SmhdBox, stco::StcoBox, stsc::StscEntry, stss::StssBox, stts::SttsEntry, tx3g::Tx3gBox,
    vmhd::VmhdBox, vp09::Vp09Box,
};
use crate::num::{narrow, to_usize};
use crate::{
    AacConfig, AudioObjectType, AvcConfig, AvcProfile, BoxType, Bytes, ChannelConfig, Error,
    FourCC, HevcConfig, MediaConfig, MediaType, Mp4Sample, Result, SampleFreqIndex, TrackType,
    TtxtConfig, Vp9Config,
};

/// A single edit list entry, describing how a segment of a track's media
/// timeline maps onto the presentation (movie) timeline.
///
/// `segment_duration` is counted in the *movie* timescale (`mvhd`) while
/// `media_time` is counted in this *track's media* timescale (`mdhd`) — the
/// two can differ. Both are expressed here as [`Duration`]s rather than raw
/// timescale ticks; the writer knows both timescales and converts internally
/// when the track is finalized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditListEntry {
    pub segment_duration: Duration,
    pub media_time: Duration,
    pub media_rate: u16,
    pub media_rate_fraction: u16,
}

fn duration_to_ticks(duration: Duration, timescale: u32) -> u64 {
    u64::try_from(duration.as_nanos() * u128::from(timescale) / 1_000_000_000).unwrap_or(u64::MAX)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackConfig {
    pub track_type: TrackType,
    pub timescale: u32,
    pub language: String,
    pub media_conf: MediaConfig,
}

impl From<MediaConfig> for TrackConfig {
    fn from(media_conf: MediaConfig) -> Self {
        match media_conf {
            MediaConfig::AvcConfig(avc_conf) => Self::from(avc_conf),
            MediaConfig::HevcConfig(hevc_conf) => Self::from(hevc_conf),
            MediaConfig::AacConfig(aac_conf) => Self::from(aac_conf),
            MediaConfig::TtxtConfig(ttxt_conf) => Self::from(ttxt_conf),
            MediaConfig::Vp9Config(vp9_config) => Self::from(vp9_config),
        }
    }
}

impl From<AvcConfig> for TrackConfig {
    fn from(avc_conf: AvcConfig) -> Self {
        Self {
            track_type: TrackType::Video,
            timescale: 1000,               // XXX
            language: String::from("und"), // XXX
            media_conf: MediaConfig::AvcConfig(avc_conf),
        }
    }
}

impl From<HevcConfig> for TrackConfig {
    fn from(hevc_conf: HevcConfig) -> Self {
        Self {
            track_type: TrackType::Video,
            timescale: 1000,               // XXX
            language: String::from("und"), // XXX
            media_conf: MediaConfig::HevcConfig(hevc_conf),
        }
    }
}

impl From<AacConfig> for TrackConfig {
    fn from(aac_conf: AacConfig) -> Self {
        Self {
            track_type: TrackType::Audio,
            timescale: 1000,               // XXX
            language: String::from("und"), // XXX
            media_conf: MediaConfig::AacConfig(aac_conf),
        }
    }
}

impl From<TtxtConfig> for TrackConfig {
    fn from(txtt_conf: TtxtConfig) -> Self {
        Self {
            track_type: TrackType::Subtitle,
            timescale: 1000,               // XXX
            language: String::from("und"), // XXX
            media_conf: MediaConfig::TtxtConfig(txtt_conf),
        }
    }
}

impl From<Vp9Config> for TrackConfig {
    fn from(vp9_conf: Vp9Config) -> Self {
        Self {
            track_type: TrackType::Video,
            timescale: 1000,               // XXX
            language: String::from("und"), // XXX
            media_conf: MediaConfig::Vp9Config(vp9_conf),
        }
    }
}

/// A run of consecutive samples of equal duration, from one `stts` entry.
#[derive(Debug, Clone, Copy)]
struct SttsRun {
    /// The 1-based id of the first sample.
    first_sample_id: u32,
    sample_count: u32,
    /// The decode time of the first sample.
    start_time: u64,
    sample_delta: u32,
}

/// The runs of the `stts` box of `trak`, with the decode time at which each
/// starts, so the time of any sample can be found without walking the table.
/// One element per `stts` entry, so their number is bounded by the size of the
/// box (not by the sample counts it declares).
fn stts_runs(trak: &TrakBox) -> Result<Vec<SttsRun>> {
    let entries = &trak.mdia.minf.stbl.stts.entries;
    let mut runs = Vec::with_capacity(entries.len());
    let mut first_sample_id: u32 = 1;
    let mut start_time: u64 = 0;
    for entry in entries.iter().filter(|entry| entry.sample_count > 0) {
        runs.push(SttsRun {
            first_sample_id,
            sample_count: entry.sample_count,
            start_time,
            sample_delta: entry.sample_delta,
        });
        first_sample_id =
            first_sample_id
                .checked_add(entry.sample_count)
                .ok_or(Error::InvalidData(
                    "attempt to sum stts entries sample_count with overflow",
                ))?;
        start_time = start_time
            .checked_add(u64::from(entry.sample_count) * u64::from(entry.sample_delta))
            .ok_or(Error::InvalidData(
                "attempt to sum stts entries durations with overflow",
            ))?;
    }
    Ok(runs)
}

/// `ticks` of a `timescale` per second, as whole units of `units_per_sec`
/// (rounded down; saturating). Zero if `timescale` is 0.
pub(crate) fn ticks_to_units(ticks: u64, timescale: u32, units_per_sec: u64) -> u64 {
    if timescale == 0 {
        return 0;
    }
    let units = u128::from(ticks) * u128::from(units_per_sec) / u128::from(timescale);
    u64::try_from(units).unwrap_or(u64::MAX)
}

#[derive(Debug)]
pub struct Mp4Track {
    pub trak: TrakBox,
    pub trafs: Vec<TrafBox>,
    pub moof_offsets: Vec<u64>,

    // Fragmented Tracks Defaults.
    pub default_sample_duration: u32,

    stts_runs: Vec<SttsRun>,
}

impl Mp4Track {
    pub(crate) fn from(trak: &TrakBox) -> Result<Self> {
        let trak = trak.clone();
        let stts_runs = stts_runs(&trak)?;
        Ok(Self {
            trak,
            trafs: Vec::new(),
            moof_offsets: Vec::new(),
            default_sample_duration: 0,
            stts_runs,
        })
    }

    #[must_use]
    pub fn track_id(&self) -> u32 {
        self.trak.tkhd.track_id
    }

    pub fn track_type(&self) -> Result<TrackType> {
        TrackType::try_from(&self.trak.mdia.hdlr.handler_type)
    }

    pub fn media_type(&self) -> Result<MediaType> {
        if self.trak.mdia.minf.stbl.stsd.avc1.is_some() {
            Ok(MediaType::H264)
        } else if self.trak.mdia.minf.stbl.stsd.hev1.is_some() {
            Ok(MediaType::H265)
        } else if self.trak.mdia.minf.stbl.stsd.vp09.is_some() {
            Ok(MediaType::VP9)
        } else if self.trak.mdia.minf.stbl.stsd.mp4a.is_some() {
            Ok(MediaType::AAC)
        } else if self.trak.mdia.minf.stbl.stsd.tx3g.is_some() {
            Ok(MediaType::TTXT)
        } else {
            Err(Error::InvalidData("unsupported media type"))
        }
    }

    pub fn box_type(&self) -> Result<FourCC> {
        if self.trak.mdia.minf.stbl.stsd.avc1.is_some() {
            Ok(FourCC::from(BoxType::Avc1Box))
        } else if self.trak.mdia.minf.stbl.stsd.hev1.is_some() {
            Ok(FourCC::from(BoxType::Hev1Box))
        } else if self.trak.mdia.minf.stbl.stsd.vp09.is_some() {
            Ok(FourCC::from(BoxType::Vp09Box))
        } else if self.trak.mdia.minf.stbl.stsd.mp4a.is_some() {
            Ok(FourCC::from(BoxType::Mp4aBox))
        } else if self.trak.mdia.minf.stbl.stsd.tx3g.is_some() {
            Ok(FourCC::from(BoxType::Tx3gBox))
        } else {
            Err(Error::InvalidData("unsupported sample entry box"))
        }
    }

    #[must_use]
    pub fn width(&self) -> u16 {
        if let Some(ref avc1) = self.trak.mdia.minf.stbl.stsd.avc1 {
            avc1.width
        } else {
            self.trak.tkhd.width.value()
        }
    }

    #[must_use]
    pub fn height(&self) -> u16 {
        if let Some(ref avc1) = self.trak.mdia.minf.stbl.stsd.avc1 {
            avc1.height
        } else {
            self.trak.tkhd.height.value()
        }
    }

    #[must_use]
    pub fn frame_rate(&self) -> f64 {
        let dur = self.duration();
        if dur.is_zero() {
            0.0
        } else {
            f64::from(self.sample_count()) / dur.as_secs_f64()
        }
    }

    pub fn sample_freq_index(&self) -> Result<SampleFreqIndex> {
        if let Some(ref mp4a) = self.trak.mdia.minf.stbl.stsd.mp4a {
            if let Some(ref esds) = mp4a.esds {
                SampleFreqIndex::try_from(esds.es_desc.dec_config.dec_specific.freq_index)
            } else {
                Err(Error::BoxInStblNotFound(self.track_id(), BoxType::EsdsBox))
            }
        } else {
            Err(Error::BoxInStblNotFound(self.track_id(), BoxType::Mp4aBox))
        }
    }

    pub fn channel_config(&self) -> Result<ChannelConfig> {
        if let Some(ref mp4a) = self.trak.mdia.minf.stbl.stsd.mp4a {
            if let Some(ref esds) = mp4a.esds {
                ChannelConfig::try_from(esds.es_desc.dec_config.dec_specific.chan_conf)
            } else {
                Err(Error::BoxInStblNotFound(self.track_id(), BoxType::EsdsBox))
            }
        } else {
            Err(Error::BoxInStblNotFound(self.track_id(), BoxType::Mp4aBox))
        }
    }

    #[must_use]
    pub fn language(&self) -> &str {
        &self.trak.mdia.mdhd.language
    }

    #[must_use]
    pub fn timescale(&self) -> u32 {
        self.trak.mdia.mdhd.timescale
    }

    /// The duration of the track, in whole microseconds. Zero if the track's
    /// timescale is 0.
    #[must_use]
    pub fn duration(&self) -> Duration {
        Duration::from_micros(ticks_to_units(
            self.trak.mdia.mdhd.duration,
            self.trak.mdia.mdhd.timescale,
            1_000_000,
        ))
    }

    #[must_use]
    pub fn bitrate(&self) -> u32 {
        if let Some(ref mp4a) = self.trak.mdia.minf.stbl.stsd.mp4a {
            if let Some(ref esds) = mp4a.esds {
                esds.es_desc.dec_config.avg_bitrate
            } else {
                0
            }
            // mp4a.esds.es_desc.dec_config.avg_bitrate
        } else {
            let dur = self.duration();
            if dur.is_zero() {
                0
            } else {
                let bits = u128::from(self.total_sample_size()) * 8;
                let bitrate = bits * 1_000_000 / dur.as_micros();
                u32::try_from(bitrate).unwrap_or(u32::MAX)
            }
        }
    }

    /// The number of samples. For a fragmented track, the sum over its
    /// truns, saturating at `u32::MAX`.
    #[must_use]
    pub fn sample_count(&self) -> u32 {
        if self.trafs.is_empty() {
            self.trak.mdia.minf.stbl.stsz.sample_count
        } else {
            self.trafs
                .iter()
                .filter_map(|traf| traf.trun.as_ref())
                .fold(0u32, |sum, trun| sum.saturating_add(trun.sample_count))
        }
    }

    pub fn video_profile(&self) -> Result<AvcProfile> {
        if let Some(ref avc1) = self.trak.mdia.minf.stbl.stsd.avc1 {
            AvcProfile::try_from((
                avc1.avcc.avc_profile_indication,
                avc1.avcc.profile_compatibility,
            ))
        } else {
            Err(Error::BoxInStblNotFound(self.track_id(), BoxType::Avc1Box))
        }
    }

    pub fn sequence_parameter_set(&self) -> Result<&[u8]> {
        if let Some(ref avc1) = self.trak.mdia.minf.stbl.stsd.avc1 {
            match avc1.avcc.sequence_parameter_sets.first() {
                Some(nal) => Ok(nal.bytes.as_ref()),
                None => Err(Error::EntryInStblNotFound(
                    self.track_id(),
                    BoxType::AvcCBox,
                    0,
                )),
            }
        } else {
            Err(Error::BoxInStblNotFound(self.track_id(), BoxType::Avc1Box))
        }
    }

    pub fn picture_parameter_set(&self) -> Result<&[u8]> {
        if let Some(ref avc1) = self.trak.mdia.minf.stbl.stsd.avc1 {
            match avc1.avcc.picture_parameter_sets.first() {
                Some(nal) => Ok(nal.bytes.as_ref()),
                None => Err(Error::EntryInStblNotFound(
                    self.track_id(),
                    BoxType::AvcCBox,
                    0,
                )),
            }
        } else {
            Err(Error::BoxInStblNotFound(self.track_id(), BoxType::Avc1Box))
        }
    }

    pub fn audio_profile(&self) -> Result<AudioObjectType> {
        if let Some(ref mp4a) = self.trak.mdia.minf.stbl.stsd.mp4a {
            if let Some(ref esds) = mp4a.esds {
                AudioObjectType::try_from(esds.es_desc.dec_config.dec_specific.profile)
            } else {
                Err(Error::BoxInStblNotFound(self.track_id(), BoxType::EsdsBox))
            }
        } else {
            Err(Error::BoxInStblNotFound(self.track_id(), BoxType::Mp4aBox))
        }
    }

    fn stsc_index(&self, sample_id: u32) -> Result<usize> {
        if self.trak.mdia.minf.stbl.stsc.entries.is_empty() {
            return Err(Error::InvalidData("no stsc entries"));
        }
        for (i, entry) in self.trak.mdia.minf.stbl.stsc.entries.iter().enumerate() {
            if sample_id < entry.first_sample {
                return if i == 0 {
                    Err(Error::InvalidData("sample not found"))
                } else {
                    Ok(i - 1)
                };
            }
        }
        Ok(self.trak.mdia.minf.stbl.stsc.entries.len() - 1)
    }

    fn chunk_offset(&self, chunk_id: u32) -> Result<u64> {
        if self.trak.mdia.minf.stbl.stco.is_none() && self.trak.mdia.minf.stbl.co64.is_none() {
            return Err(Error::InvalidData("must have either stco or co64 boxes"));
        }
        if let Some(ref stco) = self.trak.mdia.minf.stbl.stco {
            if let Some(offset) = to_usize(chunk_id)
                .checked_sub(1)
                .and_then(|idx| stco.entries.get(idx))
            {
                return Ok(u64::from(*offset));
            }
            return Err(Error::EntryInStblNotFound(
                self.track_id(),
                BoxType::StcoBox,
                chunk_id,
            ));
        } else if let Some(ref co64) = self.trak.mdia.minf.stbl.co64 {
            if let Some(offset) = to_usize(chunk_id)
                .checked_sub(1)
                .and_then(|idx| co64.entries.get(idx))
            {
                return Ok(*offset);
            }
            return Err(Error::EntryInStblNotFound(
                self.track_id(),
                BoxType::Co64Box,
                chunk_id,
            ));
        }
        Err(Error::Box2NotFound(BoxType::StcoBox, BoxType::Co64Box))
    }

    fn ctts_index(&self, ctts: &CttsBox, sample_id: u32) -> Result<(usize, u32)> {
        let mut sample_count: u32 = 1;
        for (i, entry) in ctts.entries.iter().enumerate() {
            let next_sample_count =
                sample_count
                    .checked_add(entry.sample_count)
                    .ok_or(Error::InvalidData(
                        "attempt to sum ctts entries sample_count with overflow",
                    ))?;
            if sample_id < next_sample_count {
                return Ok((i, sample_count));
            }
            sample_count = next_sample_count;
        }

        Err(Error::EntryInStblNotFound(
            self.track_id(),
            BoxType::CttsBox,
            sample_id,
        ))
    }

    /// return `(traf_idx, sample_idx_in_trun)`
    fn find_traf_idx_and_sample_idx(&self, sample_id: u32) -> Option<(usize, usize)> {
        let global_idx = sample_id.checked_sub(1)?;
        let mut offset = 0;
        for (traf_idx, traf) in self.trafs.iter().enumerate() {
            if let Some(trun) = &traf.trun {
                let sample_count = trun.sample_count;
                if sample_count > (global_idx - offset) {
                    return Some((traf_idx, to_usize(global_idx - offset)));
                }
                // No overflow: the sum is at most global_idx.
                offset += sample_count;
            }
        }
        None
    }

    fn sample_size(&self, sample_id: u32) -> Result<u32> {
        if self.trafs.is_empty() {
            let stsz = &self.trak.mdia.minf.stbl.stsz;
            if stsz.sample_size > 0 {
                return Ok(stsz.sample_size);
            }
            if let Some(size) = to_usize(sample_id)
                .checked_sub(1)
                .and_then(|idx| stsz.sample_sizes.get(idx))
            {
                Ok(*size)
            } else {
                Err(Error::EntryInStblNotFound(
                    self.track_id(),
                    BoxType::StszBox,
                    sample_id,
                ))
            }
        } else if let Some((traf_idx, sample_idx)) = self.find_traf_idx_and_sample_idx(sample_id) {
            // find_traf_idx_and_sample_idx only finds trafs with a trun.
            if let Some(size) = self.trafs[traf_idx]
                .trun
                .as_ref()
                .and_then(|trun| trun.sample_sizes.get(sample_idx))
            {
                Ok(*size)
            } else {
                Err(Error::EntryInTrunNotFound(
                    self.track_id(),
                    BoxType::TrunBox,
                    sample_id,
                ))
            }
        } else {
            Err(Error::BoxInTrafNotFound(self.track_id(), BoxType::TrafBox))
        }
    }

    fn total_sample_size(&self) -> u64 {
        let stsz = &self.trak.mdia.minf.stbl.stsz;
        if stsz.sample_size > 0 {
            u64::from(stsz.sample_size) * u64::from(self.sample_count())
        } else {
            let mut total_size = 0;
            for size in &stsz.sample_sizes {
                total_size += u64::from(*size);
            }
            total_size
        }
    }

    pub fn sample_offset(&self, sample_id: u32) -> Result<u64> {
        if self.trafs.is_empty() {
            let stsc_index = self.stsc_index(sample_id)?;

            // stsc_index returns an index into the entries.
            let stsc_entry = &self.trak.mdia.minf.stbl.stsc.entries[stsc_index];

            let first_chunk = stsc_entry.first_chunk;
            let first_sample = stsc_entry.first_sample;
            let samples_per_chunk = stsc_entry.samples_per_chunk;
            if samples_per_chunk == 0 {
                return Err(Error::InvalidData("stsc entry with 0 samples per chunk"));
            }

            let chunk_id = sample_id
                .checked_sub(first_sample)
                .map(|n| n / samples_per_chunk)
                .and_then(|n| n.checked_add(first_chunk))
                .ok_or(Error::InvalidData(
                    "attempt to calculate stsc chunk_id with overflow",
                ))?;

            let chunk_offset = self.chunk_offset(chunk_id)?;

            let first_sample_in_chunk = sample_id - (sample_id - first_sample) % samples_per_chunk;

            let mut sample_offset: u64 = 0;
            for i in first_sample_in_chunk..sample_id {
                sample_offset += u64::from(self.sample_size(i)?);
            }

            Ok(chunk_offset + sample_offset)
        } else if let Some((traf_idx, sample_idx)) = self.find_traf_idx_and_sample_idx(sample_id) {
            let mut sample_offset = self.trafs[traf_idx]
                .tfhd
                .base_data_offset
                .unwrap_or(self.moof_offsets[traf_idx]);

            if let Some(data_offset) = self.trafs[traf_idx]
                .trun
                .as_ref()
                .and_then(|trun| trun.data_offset)
            {
                sample_offset = sample_offset
                    .checked_add_signed(i64::from(data_offset))
                    .ok_or(Error::InvalidData(
                        "attempt to calculate trun sample offset with overflow",
                    ))?;
            }

            let first_sample_in_trun =
                sample_id - narrow::<u32, _>(sample_idx, "trun sample index")?;
            for i in first_sample_in_trun..sample_id {
                sample_offset = sample_offset
                    .checked_add(u64::from(self.sample_size(i)?))
                    .ok_or(Error::InvalidData(
                        "attempt to calculate trun entry sample offset with overflow",
                    ))?;
            }

            Ok(sample_offset)
        } else {
            Err(Error::BoxInTrafNotFound(self.track_id(), BoxType::TrafBox))
        }
    }

    pub(crate) fn sample_time(&self, sample_id: u32) -> Result<(u64, u32)> {
        if self.trafs.is_empty() {
            let not_found =
                || Error::EntryInStblNotFound(self.track_id(), BoxType::SttsBox, sample_id);
            // The last run starting at or before `sample_id`.
            let idx = self
                .stts_runs
                .partition_point(|run| run.first_sample_id <= sample_id);
            let run = idx
                .checked_sub(1)
                .and_then(|idx| self.stts_runs.get(idx))
                .ok_or_else(not_found)?;
            let offset = sample_id - run.first_sample_id;
            if offset >= run.sample_count {
                return Err(not_found());
            }
            // Cannot overflow: the end of the run was summed with checks.
            let start_time = run.start_time + u64::from(offset) * u64::from(run.sample_delta);
            Ok((start_time, run.sample_delta))
        } else {
            let mut base_start_time = 0;
            let mut default_sample_duration = self.default_sample_duration;
            if let Some((traf_idx, sample_idx)) = self.find_traf_idx_and_sample_idx(sample_id) {
                let traf = &self.trafs[traf_idx];
                if let Some(tfdt) = &traf.tfdt {
                    base_start_time = tfdt.base_media_decode_time;
                }
                if let Some(duration) = traf.tfhd.default_sample_duration {
                    default_sample_duration = duration;
                }
                if let Some(trun) = &traf.trun
                    && TrunBox::FLAG_SAMPLE_DURATION & trun.flags != 0
                {
                    let mut start_offset = 0u64;
                    for duration in &trun.sample_durations[..sample_idx] {
                        start_offset = start_offset.checked_add(u64::from(*duration)).ok_or(
                            Error::InvalidData("attempt to sum sample durations with overflow"),
                        )?;
                    }
                    let duration = trun.sample_durations[sample_idx];
                    let start_time = base_start_time
                        .checked_add(start_offset)
                        .ok_or(Error::InvalidData("sample start time overflows"))?;
                    return Ok((start_time, duration));
                }
            }
            let previous_samples = sample_id
                .checked_sub(1)
                .ok_or(Error::InvalidData("sample ids start at 1"))?;
            let start_time = u64::from(previous_samples)
                .checked_mul(u64::from(default_sample_duration))
                .and_then(|start_offset| base_start_time.checked_add(start_offset))
                .ok_or(Error::InvalidData("sample start time overflows"))?;
            Ok((start_time, default_sample_duration))
        }
    }

    fn sample_rendering_offset(&self, sample_id: u32) -> i32 {
        if !self.trafs.is_empty() {
            if let Some((traf_idx, sample_idx)) = self.find_traf_idx_and_sample_idx(sample_id)
                && let Some(cts) = self.trafs[traf_idx]
                    .trun
                    .as_ref()
                    .and_then(|trun| trun.sample_cts.get(sample_idx))
            {
                // Signed in version 1 truns; version 0 values above
                // i32::MAX are not expected in practice.
                return cts.cast_signed();
            }
        } else if let Some(ref ctts) = self.trak.mdia.minf.stbl.ctts
            && let Ok((ctts_index, _)) = self.ctts_index(ctts, sample_id)
        {
            return ctts.entries[ctts_index].sample_offset;
        }
        0
    }

    fn is_sync_sample(&self, sample_id: u32) -> bool {
        if !self.trafs.is_empty() {
            let sample_sizes_count =
                self.sample_count() / u32::try_from(self.trafs.len()).unwrap_or(u32::MAX);
            return sample_id == 1
                || (sample_sizes_count != 0 && sample_id.is_multiple_of(sample_sizes_count));
        }

        if let Some(ref stss) = self.trak.mdia.minf.stbl.stss {
            stss.entries.binary_search(&sample_id).is_ok()
        } else {
            true
        }
    }

    pub(crate) fn read_sample<R: Read + Seek>(
        &self,
        reader: &mut R,
        sample_id: u32,
    ) -> Result<Option<Mp4Sample>> {
        let sample_offset = match self.sample_offset(sample_id) {
            Ok(offset) => offset,
            Err(Error::EntryInStblNotFound(_, _, _)) => return Ok(None),
            Err(err) => return Err(err),
        };
        let sample_size = match self.sample_size(sample_id) {
            Ok(size) => size,
            Err(Error::EntryInStblNotFound(_, _, _)) => return Ok(None),
            Err(err) => return Err(err),
        };

        // Read without first allocating the declared size, which a damaged
        // file can make arbitrarily large: the buffer grows only as data is
        // actually read.
        reader.seek(SeekFrom::Start(sample_offset))?;
        let mut buffer = Vec::with_capacity(to_usize(cmp::min(sample_size, 1 << 24)));
        reader
            .take(u64::from(sample_size))
            .read_to_end(&mut buffer)?;
        if buffer.len() != to_usize(sample_size) {
            return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
        }

        let (start_time, duration) = self.sample_time(sample_id)?;
        let rendering_offset = self.sample_rendering_offset(sample_id);
        let is_sync = self.is_sync_sample(sample_id);

        Ok(Some(Mp4Sample {
            start_time,
            duration,
            rendering_offset,
            is_sync,
            bytes: Bytes::from(buffer),
        }))
    }
}

// TODO creation_time, modification_time
#[derive(Debug, Default)]
pub(crate) struct Mp4TrackWriter {
    trak: TrakBox,

    sample_id: u32,
    fixed_sample_size: u32,
    is_fixed_sample_size: bool,
    chunk_samples: u32,
    chunk_duration: u32,
    chunk_buffer: BytesMut,

    samples_per_chunk: u32,
    duration_per_chunk: u32,

    edit_list: Vec<EditListEntry>,

    /// The file offset of each chunk written. Saved as an stco box, or as
    /// co64 if an offset needs 64 bits.
    chunk_offsets: Vec<u64>,
}

impl Mp4TrackWriter {
    pub(crate) fn new(track_id: u32, config: &TrackConfig) -> Self {
        let mut trak = TrakBox::default();
        trak.tkhd.track_id = track_id;
        trak.mdia.mdhd.timescale = config.timescale;
        trak.mdia.mdhd.language.clone_from(&config.language);
        trak.mdia.hdlr.handler_type = config.track_type.into();
        match config.media_conf {
            MediaConfig::AvcConfig(ref avc_config) => {
                trak.tkhd.set_width(avc_config.width);
                trak.tkhd.set_height(avc_config.height);

                let vmhd = VmhdBox::default();
                trak.mdia.minf.vmhd = Some(vmhd);

                let avc1 = Avc1Box::new(avc_config);
                trak.mdia.minf.stbl.stsd.avc1 = Some(avc1);
            }
            MediaConfig::HevcConfig(ref hevc_config) => {
                trak.tkhd.set_width(hevc_config.width);
                trak.tkhd.set_height(hevc_config.height);

                let vmhd = VmhdBox::default();
                trak.mdia.minf.vmhd = Some(vmhd);

                let hev1 = Hev1Box::new(hevc_config);
                trak.mdia.minf.stbl.stsd.hev1 = Some(hev1);
            }
            MediaConfig::Vp9Config(ref config) => {
                trak.tkhd.set_width(config.width);
                trak.tkhd.set_height(config.height);

                trak.mdia.minf.stbl.stsd.vp09 = Some(Vp09Box::new(config));
            }
            MediaConfig::AacConfig(ref aac_config) => {
                let smhd = SmhdBox::default();
                trak.mdia.minf.smhd = Some(smhd);

                let mp4a = Mp4aBox::new(aac_config);
                trak.mdia.minf.stbl.stsd.mp4a = Some(mp4a);
            }
            MediaConfig::TtxtConfig(ref _ttxt_config) => {
                let tx3g = Tx3gBox::default();
                trak.mdia.minf.stbl.stsd.tx3g = Some(tx3g);
            }
        }
        Mp4TrackWriter {
            trak,
            chunk_buffer: BytesMut::new(),
            sample_id: 1,
            duration_per_chunk: config.timescale, // 1 second
            ..Self::default()
        }
    }

    pub(crate) fn set_edit_list(&mut self, edit_list: Vec<EditListEntry>) {
        self.edit_list = edit_list;
    }

    fn update_sample_sizes(&mut self, size: u32) {
        if self.trak.mdia.minf.stbl.stsz.sample_count == 0 {
            if size == 0 {
                self.trak.mdia.minf.stbl.stsz.sample_size = 0;
                self.is_fixed_sample_size = false;
                self.trak.mdia.minf.stbl.stsz.sample_sizes.push(0);
            } else {
                self.trak.mdia.minf.stbl.stsz.sample_size = size;
                self.fixed_sample_size = size;
                self.is_fixed_sample_size = true;
            }
        } else if self.is_fixed_sample_size {
            if self.fixed_sample_size != size {
                self.is_fixed_sample_size = false;
                if self.trak.mdia.minf.stbl.stsz.sample_size > 0 {
                    self.trak.mdia.minf.stbl.stsz.sample_size = 0;
                    for _ in 0..self.trak.mdia.minf.stbl.stsz.sample_count {
                        self.trak
                            .mdia
                            .minf
                            .stbl
                            .stsz
                            .sample_sizes
                            .push(self.fixed_sample_size);
                    }
                }
                self.trak.mdia.minf.stbl.stsz.sample_sizes.push(size);
            }
        } else {
            self.trak.mdia.minf.stbl.stsz.sample_sizes.push(size);
        }
        self.trak.mdia.minf.stbl.stsz.sample_count += 1;
    }

    fn update_sample_times(&mut self, dur: u32) {
        if let Some(ref mut entry) = self.trak.mdia.minf.stbl.stts.entries.last_mut()
            && entry.sample_delta == dur
        {
            entry.sample_count += 1;
            return;
        }

        let entry = SttsEntry {
            sample_count: 1,
            sample_delta: dur,
        };
        self.trak.mdia.minf.stbl.stts.entries.push(entry);
    }

    fn update_rendering_offsets(&mut self, offset: i32) {
        let ctts = if let Some(ref mut ctts) = self.trak.mdia.minf.stbl.ctts {
            ctts
        } else {
            if offset == 0 {
                return;
            }
            let mut ctts = CttsBox::default();
            if self.sample_id > 1 {
                let entry = CttsEntry {
                    sample_count: self.sample_id - 1,
                    sample_offset: 0,
                };
                ctts.entries.push(entry);
            }
            self.trak.mdia.minf.stbl.ctts.insert(ctts)
        };

        if let Some(ref mut entry) = ctts.entries.last_mut()
            && entry.sample_offset == offset
        {
            entry.sample_count += 1;
            return;
        }

        let entry = CttsEntry {
            sample_count: 1,
            sample_offset: offset,
        };
        ctts.entries.push(entry);
    }

    fn update_sync_samples(&mut self, is_sync: bool) {
        if let Some(ref mut stss) = self.trak.mdia.minf.stbl.stss {
            if !is_sync {
                return;
            }

            stss.entries.push(self.sample_id);
        } else {
            if !is_sync {
                return;
            }

            // Create the stts box if not found and push the entry.
            let mut stss = StssBox::default();
            stss.entries.push(self.sample_id);
            self.trak.mdia.minf.stbl.stss = Some(stss);
        }
    }

    fn is_chunk_full(&self) -> bool {
        if self.samples_per_chunk > 0 {
            self.chunk_samples >= self.samples_per_chunk
        } else {
            self.chunk_duration >= self.duration_per_chunk
        }
    }

    fn update_durations(&mut self, dur: u32, movie_timescale: u32) {
        self.trak.mdia.mdhd.duration += u64::from(dur);
        if self.trak.mdia.mdhd.duration > u64::from(u32::MAX) {
            self.trak.mdia.mdhd.version = 1;
        }
        self.trak.tkhd.duration +=
            u64::from(dur) * u64::from(movie_timescale) / u64::from(self.trak.mdia.mdhd.timescale);
        if self.trak.tkhd.duration > u64::from(u32::MAX) {
            self.trak.tkhd.version = 1;
        }
    }

    pub(crate) fn write_sample<W: Write + Seek>(
        &mut self,
        writer: &mut W,
        sample: &Mp4Sample,
        movie_timescale: u32,
    ) -> Result<u64> {
        self.chunk_buffer.extend_from_slice(&sample.bytes);
        self.chunk_samples += 1;
        self.chunk_duration += sample.duration;
        self.update_sample_sizes(narrow(sample.bytes.len(), "sample larger than 4 GiB")?);
        self.update_sample_times(sample.duration);
        self.update_rendering_offsets(sample.rendering_offset);
        self.update_sync_samples(sample.is_sync);
        if self.is_chunk_full() {
            self.write_chunk(writer)?;
        }
        self.update_durations(sample.duration, movie_timescale);

        self.sample_id += 1;

        Ok(self.trak.tkhd.duration)
    }

    fn chunk_count(&self) -> Result<u32> {
        narrow(self.chunk_offsets.len(), "more than 2^32 chunks")
    }

    fn update_sample_to_chunk(&mut self, chunk_id: u32) {
        if let Some(entry) = self.trak.mdia.minf.stbl.stsc.entries.last()
            && entry.samples_per_chunk == self.chunk_samples
        {
            return;
        }

        let entry = StscEntry {
            first_chunk: chunk_id,
            samples_per_chunk: self.chunk_samples,
            sample_description_index: 1,
            first_sample: self.sample_id - self.chunk_samples + 1,
        };
        self.trak.mdia.minf.stbl.stsc.entries.push(entry);
    }

    fn update_chunk_offsets(&mut self, offset: u64) {
        self.chunk_offsets.push(offset);
    }

    fn write_chunk<W: Write + Seek>(&mut self, writer: &mut W) -> Result<()> {
        if self.chunk_buffer.is_empty() {
            return Ok(());
        }
        let chunk_offset = writer.stream_position()?;

        writer.write_all(&self.chunk_buffer)?;

        self.update_sample_to_chunk(self.chunk_count()? + 1);
        self.update_chunk_offsets(chunk_offset);

        self.chunk_buffer.clear();
        self.chunk_samples = 0;
        self.chunk_duration = 0;

        Ok(())
    }

    fn max_sample_size(&self) -> u32 {
        if self.trak.mdia.minf.stbl.stsz.sample_size > 0 {
            self.trak.mdia.minf.stbl.stsz.sample_size
        } else {
            let mut max_size = 0;
            for sample_size in &self.trak.mdia.minf.stbl.stsz.sample_sizes {
                max_size = cmp::max(max_size, *sample_size);
            }
            max_size
        }
    }

    pub(crate) fn write_end<W: Write + Seek>(
        &mut self,
        writer: &mut W,
        movie_timescale: u32,
    ) -> Result<TrakBox> {
        self.write_chunk(writer)?;

        let max_sample_size = self.max_sample_size();
        if let Some(ref mut mp4a) = self.trak.mdia.minf.stbl.stsd.mp4a
            && let Some(ref mut esds) = mp4a.esds
        {
            esds.es_desc.dec_config.buffer_size_db = max_sample_size;
        }
        // TODO
        // mp4a.esds.es_desc.dec_config.max_bitrate
        // mp4a.esds.es_desc.dec_config.avg_bitrate
        let co64 = Co64Box {
            entries: self.chunk_offsets.clone(),
            ..Co64Box::default()
        };
        if let Ok(stco) = StcoBox::try_from(&co64) {
            self.trak.mdia.minf.stbl.stco = Some(stco);
            self.trak.mdia.minf.stbl.co64 = None;
        } else {
            self.trak.mdia.minf.stbl.stco = None;
            self.trak.mdia.minf.stbl.co64 = Some(co64);
        }

        if !self.edit_list.is_empty() {
            let media_timescale = self.trak.mdia.mdhd.timescale;
            let entries = self
                .edit_list
                .iter()
                .map(|entry| {
                    Ok(ElstEntry {
                        segment_duration: duration_to_ticks(
                            entry.segment_duration,
                            movie_timescale,
                        ),
                        media_time: narrow(
                            duration_to_ticks(entry.media_time, media_timescale),
                            "edit list media_time too large",
                        )?,
                        media_rate: entry.media_rate,
                        media_rate_fraction: entry.media_rate_fraction,
                    })
                })
                .collect::<Result<_>>()?;
            self.trak.edts = Some(EdtsBox {
                elst: Some(ElstBox {
                    version: 0,
                    flags: 0,
                    entries,
                }),
            });
        }

        Ok(self.trak.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mp4box::stts::SttsEntry;

    fn track(entries: &[(u32, u32)]) -> Result<Mp4Track> {
        let mut trak = TrakBox::default();
        trak.mdia.minf.stbl.stts.entries = entries
            .iter()
            .map(|&(sample_count, sample_delta)| SttsEntry {
                sample_count,
                sample_delta,
            })
            .collect();
        Mp4Track::from(&trak)
    }

    #[test]
    fn test_sample_time_runs() {
        // Samples 1-3 last 10, an empty run, samples 4-5 last 20, sample 6
        // lasts 5.
        let track = track(&[(3, 10), (0, 99), (2, 20), (1, 5)]).unwrap();
        let times: Vec<_> = (1..=6).map(|id| track.sample_time(id).unwrap()).collect();
        assert_eq!(
            times,
            [(0, 10), (10, 10), (20, 10), (30, 20), (50, 20), (70, 5)]
        );
        assert!(track.sample_time(0).is_err());
        assert!(track.sample_time(7).is_err());
        assert!(track.sample_time(u32::MAX).is_err());
    }

    #[test]
    fn test_sample_time_huge_counts() {
        // Declared sample counts cost nothing until a sample is looked up.
        let track = track(&[(u32::MAX - 1, 1)]).unwrap();
        assert_eq!(
            track.sample_time(u32::MAX - 1).unwrap(),
            (u64::from(u32::MAX - 2), 1)
        );
        // More samples than ids.
        assert!(tests::track(&[(u32::MAX - 1, 1), (2, 1)]).is_err());
    }
}
